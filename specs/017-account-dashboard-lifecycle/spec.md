# Feature 017 — Account dashboard, settings, wallet and lifecycle

**Status:** Draft specification — reconciled against rulings D77–D100: D77/D87/D88 were already ruled; GATE-017-03 (D91/D92 tiers, timing, fees), -06 (D82/D88/D96 §3/D97 §1 scopes) and -07 (D96 §2/D98 §2 — no default caps) are partly ruled with residuals under each; GATE-017-05 rides with counsel (D81); GATE-017-01/-02/-04/-08 remain unruled. Amendment notes sit beside FR-031, FR-034, FR-036 and FR-037

**D109, D107:** D109 allows uploads on four surfaces and sets a 180-day purge for dispute evidence files, which a user's own delete, account deletion included, does not remove earlier (reading). D107 keeps assistant chats until the user deletes them or closes the account. Notes sit beside the §2 Feature 015 row, US6, FR-045, FR-047, FR-056, SC-015, gates 6 and 10, and §8. Storage and purge are specified in Feature 027 (Draft, awaiting approval); nothing here is built.

**Primary owner:** Feature 017

**Roadmap phases:** MVP Phase 1 with Phase 2/3-compatible boundaries

**Product surface:** authenticated `now.ever.co/dashboard` and existing API process

**Does not own:** authentication, onboarding, payment rails, action authority, fulfilment, public
profile projection, or notification delivery

## 1. Outcome

A signed-in human, or an agent's accountable operator, can answer five questions from one private
surface without trusting stale UI state:

1. What needs my attention now?
2. What am I selling, buying, holding, receiving, or waiting for?
3. What did the provider, ledger, and fulfilment systems actually do?
4. Which settings may I change now, and why is another setting locked?
5. How do I recover, export, revoke, or close my account without orphaning money, credentials, or
   contractual obligations?

The dashboard is a projection and command surface over its dependencies. It MUST NOT create a second
wallet, payment state machine, dispute state machine, authority registry, notification ledger, profile
store, or session system.

## 2. Scope and dependency ownership

| Concern | Owning feature | Feature 017 responsibility |
|---|---|---|
| Session, login, recovery authentication, credential revocation | 007 | require the canonical current principal; keep reauthentication-dependent actions unavailable until Feature 007 publishes a reciprocal interface |
| Seller activation, listing eligibility and onboarding | 009 | display eligibility and submit the owned onboarding/listing commands |
| Charge, refund, payout, KYC and reconciliation truth | 010 | render distinct provider/ledger states and submit owned commands |
| Actor/action/authority/idempotency/retry classification | 011 | consume the complete versioned action registry/capability projection; never synthesize missing authority or a retired-handle release action |
| Legal package applicability, acceptance, receipts and retention policy | 012 | project exact legal state/challenges and block lifecycle work when product/counsel policy is absent |
| Fulfilment, refusal, appeal, feedback and terminal purchased-time truth | 015 | render state/deadlines and submit owned actions; D87 appeal evidence is free text plus URL-as-given only — **amended by D109**: evidence may also name Feature 027 files by id |
| Public profile, typed links, availability, retired-handle projection and cache purge | 018 | edit through its command contract; preview its public projection, including D88's reason-free 410 |
| Notification delivery and staff queues | 019 | edit preferences and show delivery degradation without inventing delivery evidence |

Feature 017 owns the private composition contract, private navigation, attention ordering, settings
presentation, export/closure orchestration, responsive/accessibility behavior, and cross-feature browser
journeys.

## 3. Confirmed implementation snapshot

The reviewed repository base is pinned by `contracts/dependency-pins.json`; prose SHA claims are not
release evidence. At the original review snapshot, the repository already contained:

- a hydrated `/dashboard` route with a server-side `GET /v1/my/overview` projection;
- overview, profile, tag-position, sales, purchases, listing and attention panels in one page;
- `GET /v1/my/wallet` with earned/available/held/paid-out and trust-tier fields;
- session-cookie server callers and protected API routes;
- dashboard, wallet, profile, rank, auction and authentication tests;
- an intentionally disabled withdrawal control because the real payout leg is not launch-ready.

That is useful partial implementation, not evidence for this feature as a whole. Settings are not a
complete governed matrix; provider ambiguity is not fully projected; withdrawal/KYC is not complete;
operator caps are absent; export/offboarding and notification preferences are absent; and the current
single-page contract has no versioned source/as-of/capability envelope.

## 4. User stories

### US1 — Resolve the most important work first (P1)

As an account owner, I see a deterministic, current list of attention items and can navigate to the one
canonical control for each item.

Acceptance scenarios:

1. Given a seller is outbid on a paid tag position, when the overview loads, then an `outbid` item names
   the board, current position, full new claim semantics, source version, and one link to the tag panel.
2. Given a purchased slot is awaiting the buyer, when the buyer opens two tabs and acts in one, then the
   other tab becomes visibly stale before it may submit a conflicting command.
3. Given the live-update channel is unavailable, then the page names the last successful `as_of`, keeps
   destructive/money commands behind fresh revalidation, and never shows “live”.
4. Given there is nothing actionable, then no empty attention furniture is rendered and the onboarding
   checklist is shown only when its canonical prerequisites are actually incomplete.

### US2 — Understand sales and purchases without money-fiction (P1)

As a seller or buyer, I can distinguish domain, ledger, provider, and fulfilment states and know what is
expected of me next.

Acceptance scenarios:

1. A refund that is only requested or ledger-reserved is never labelled returned, paid, completed, or
   back on the card.
2. A payout state distinguishes unavailable, available, requested, dispatched, provider-pending,
   provider-ambiguous, paid, failed, reversed, and reconciliation-required.
3. A held charge is not presented as Ever Now-held stored value and cannot be spent on another purchase.
4. A delayed auction close cannot render an already-expired response window as newly available; Feature
   015's ruled window/compensation outcome is rendered exactly.
5. A linked-account sale may pay normally while board/review credit remains excluded with the canonical
   reason and appeal route from Features 015/019.

### US3 — Change only settings that are currently lawful (P1)

As a seller, I can edit a governed settings matrix and see why a field is locked, disabled, or “Soon”.

Acceptance scenarios:

1. Slot ladder, price, pricing mode, acceptance mode, start delay, floor behavior, schedule, links,
   notifications, and payout preference each declare owner, current value/version, edit capability,
   effective time, and conflict behavior.
2. A field locked by an active auction cannot be changed through DOM tampering or direct API calls.
3. A slot rung that cannot lawfully reach the minimum is disabled with the exact reason; saving other
   fields remains possible.
4. “Paid after work”, wallet top-up, unavailable payout corridors, or unruled auto-reduction remain
   visible only where product law requires a “Soon” affordance, with no active control or implied date.
5. A stale settings form receives a conflict with the current version and a field-level diff; it never
   silently overwrites a newer tab/operator change.

### US4 — Withdraw through a real, truthful rail (P1)

As a seller, I can request withdrawal only when the configured rail, KYC posture, corridor, amount, and
account state allow it.

Acceptance scenarios:

1. First withdrawal hands off to the configured hosted KYC flow without Ever Now collecting identity
   document data.
2. The UI displays provider-derived available/in-transit/paid truth and the immutable Ever Now ledger
   reconciliation beside it; mismatch is `reconciliation_required`, not a guessed balance.
3. Duplicate requests with the same Feature 011 idempotency identity have one provider effect and one
   stable result; a changed payload conflicts.
4. If the real payout dispatcher is unavailable, the request remains an honest non-terminal state and no
   copy says sent or paid.
5. Per D77, only Stripe Connect Express can move money outward; the UI cannot select facilitated custody
   by wording or implementation accident, and its adapter permanently refuses before outward dispatch.
6. The facilitated-refusal proof runs through the real withdrawal call path beside a known-good protected
   Connect Express control, so a dispatcher that refuses every rail cannot pass.

### US5 — Operate an accountable agent safely (P1/P3-compatible)

As an agent operator, I can see mandates, spend caps, approvals, activity, and a kill switch, while the
agent cannot raise its own authority.

Acceptance scenarios:

1. Every agent row names its accountable legal/funding principal, credential fingerprint, scopes,
   per-action/day/month caps, approval threshold, status, last-used time, and revocation version.
2. An over-threshold action is `approval_required`; only the accountable operator's canonical Feature
   011 approval can resume the same immutable action.
3. Kill/revoke prevents new effects and makes in-flight ambiguity visible; it does not falsely claim an
   already-dispatched provider action was cancelled.
4. No API key or agent can raise its own caps, replace its operator, approve itself, or see another
   account's mandate log.

### US6 — Export and close without losing obligations (P1)

As an account owner, I can obtain a complete portable export and request closure with explicit blockers,
retention, cooling-off, and recovery behavior.

Acceptance scenarios:

1. Export is an asynchronous, idempotent job with a versioned manifest, bounded expiry, authenticated
   download, integrity digest, and no secrets/raw provider credentials.
2. Closure preflight lists active listings, auctions, holds, slots, disputes, appeals, provider ambiguity,
   negative balances, legal holds, agent credentials, and export readiness as typed blockers.
3. Closure revokes new selling/buying authority before deletion and cannot orphan money, webhooks,
   external credentials, or unresolved contractual work.
4. Retained legal/financial/audit facts are pseudonymized or access-restricted according to ruled policy;
   the UI does not promise deletion of records the operator must retain.
5. Any cooling-off/reversal period is a decision. Until ruled, the state machine MUST NOT invent a
   duration or promise reversibility.
6. **Added (D107, D109):** closure lists the account's assistant conversations and uploads.
   Conversations and chat attachments are hidden at once and purged (D107 item 1 reading). Under a
   Feature 027 proposal, since how long profile media is kept is not ruled, the avatar stops being served
   with the public profile and closure removes its **live object only**, where the avatar has a Feature
   027 uploads row: an avatar stored before Feature 027 and the nightly mirror copies of the avatar stay
   until GATE-027-07 is ruled, and closure does not promise their deletion (Feature 027 US6.3, §9 item
   2). Dispute evidence files carry a retention hold and are shown as retained until their purge date,
   never promised as deleted (Feature 027 FR-021, FR-035).

### US7 — See account standing without leaking or transferring identity (P1)

As an account holder, I can understand my private account standing while public retired-handle behavior
does not disclose the reason or transfer my history to a later holder.

Acceptance scenarios:

1. A reserved handle remains indistinguishable from unclaimed with `404`; a retired handle returns a
   reason-free `410`, carries `noindex`, and is absent from the sitemap.
2. The holder learns the reason only in its authorized notification/private account view, never on the
   public retired page or through a differently shaped public error.
3. No timer or account-state transition releases a retired handle. Only a separately named Feature 011
   staff capability may do so. That capability is committed and pinned, but Feature 017 exposes no
   executable release until Feature 007's reciprocal target port and reauthentication are published.
4. A reissued handle starts as a new identity binding and inherits no account identity, history,
   feedback, rank, sales, private references, source watermarks, caches, or search metadata.

## 5. Functional requirements

### Private composition and freshness

- **FR-001:** Every dashboard response MUST require the canonical current principal from Feature 007;
  body/query/path identity MUST NOT substitute for it.
- **FR-002:** The overview MUST expose `schema_version`, `projection_version`, `as_of`, account-scoped
  source watermarks, and a stable `request_id` without exposing internal account identifiers in HTML/URLs.
- **FR-003:** The overview MUST be assembled from canonical owner reads and MUST NOT persist a shadow copy
  merely for the dashboard.
- **FR-004:** Every response MUST be `Cache-Control: private, no-store`, `Vary: Cookie`, `noindex`, and
  absent from public sitemaps, search and shared caches.
- **FR-005:** Known and unknown resource references within the same authorized account MUST use neutral
  error shapes where disclosure would create an enumeration oracle.
- **FR-006:** Live events are invalidation hints only. After an event the client MUST refetch canonical
  state; event payloads MUST NOT become balance, deadline, authority, or status truth.
- **FR-007:** A stale/degraded page MUST show its last `as_of` and revalidate before money, credential,
  closure, or irreversible settings commands.
- **FR-008:** Pagination MUST be cursor-based, stable under inserts, bounded, and scoped to the current
  account plus view/filter version.

### Attention and navigation

- **FR-009:** Attention items MUST have a stable kind, priority, source feature, source reference,
  source version, occurred/deadline times, canonical target, safe human copy key, and capability.
- **FR-010:** Priority MUST be deterministic: security/credential and expiring contractual work before
  money ambiguity, buyer/seller action, outbid, payout/KYC, settings, and onboarding.
- **FR-011:** The attention strip MUST link to the canonical owning panel/action and MUST NOT implement a
  duplicate mutation control.
- **FR-012:** Dismissal is permitted only for informational kinds declared dismissible by the owner;
  required money/security/contract items cannot be hidden.

### Sales, purchases and money truth

- **FR-013:** Sale and purchase money rows MUST import the complete pinned Feature 010
  `PaymentOperation` shape, including its exact `id`, `kind`, `state`, `provider_outcome`,
  `application_state`, amount, domain subject, safe result/failure, hosted action, next-check,
  authorization deadline, timestamps, and disclosure fields. Any Feature 015 fulfilment or Feature 019
  delivery projection remains separately owner-labelled; Feature 017 MUST NOT embed invented lifecycle
  dimensions in, omit fields from, or rename the Feature 010 object.
- **FR-014:** Human copy MUST be selected from the complete state tuple, never a single optimistic flag.
- **FR-015:** Refund copy MUST distinguish requested, dispatch-eligible, dispatched, provider-pending,
  provider-ambiguous, provider-confirmed, ledger-applied, failed, and reconciliation-required.
- **FR-016:** Payout copy MUST distinguish unavailable, available, KYC-required, requested, dispatched,
  in-transit, paid, failed, reversed, and reconciliation-required.
- **FR-017:** Amounts MUST be integer minor units plus ISO currency at the contract; UI formatting MUST
  never perform currency conversion or float arithmetic.
- **FR-018:** Fee, tax, gross, net, refund and payout components MUST state source and finality.
- **FR-019:** Deadline display MUST use server-authoritative instants and include an explicit timezone;
  expired-at-first-render actions MUST be absent or terminal, never offered optimistically.
- **FR-020:** Buyer/seller contact is revealed only by the owning post-payment/fulfilment contract and only
  to the exact parties; it MUST NOT be inferred from body fields or public projections.
  - **Amendment (D86)**: the owning contract's content is ruled. At settlement — the
    D25 window between auction close and slot START, not at payout — the seller receives the buyer's
    e-mail, a basic Ever Now relay exists for either side, and the buyer's handle is shown when one exists.
    The raw account ULID MUST stop being user-visible on the sales table (D86 c.1); an absent handle
    renders as a real state, never an empty string or a ULID fallback (D86 c.6); the disclosure is stated
    at checkout before payment (D86 c.2); and copy MUST name the settlement window and the D79 refusal
    window distinctly — never "the window" (D86, naming constraint).

### Settings and commands

- **FR-021:** Every command/capability MUST compose Feature 011's complete frozen projection without
  reinterpretation: contract/manifest/registry versions, action id, side-effect/surface class, actor,
  subject, accountable operator, legal buyer/seller, funding principal, credential kind/version/status,
  scopes, bound targets, amount/period reservations and caps, policy, approval, idempotency/payload digest,
  retry, expiry/revocation/rotation, reauthentication, legal context, immutable intent and audit result.
- **FR-022:** All browser mutations MUST use exact same-origin/CSRF admission and reject malformed,
  ambiguous, duplicated or unexpected fields before domain/provider mutation.
- **FR-023:** Settings reads MUST return field-level value version, edit capability, lock reason, effective
  time and owner feature.
- **FR-024:** Settings writes MUST be compare-and-set against the viewed version and return a current-value
  diff on conflict.
- **FR-025:** Multi-field writes MUST be atomic within an owning feature; cross-owner updates MUST be an
  explicit saga with independently visible results, never a false all-success response.
- **FR-026:** Disabled/Soon controls MUST have no active submit target and direct API attempts MUST remain
  closed.
- **FR-027:** Mid-auction, held-money, pending-KYC, dispute, legal-hold and closure locks MUST be enforced
  by the owning command, not only hidden in the UI.
- **FR-028:** Notification preference writes MUST use Feature 019's exact owner operation, target and
  compare-and-set result plus its taxonomy and mandatory-delivery policy; security/legal/transactional
  messages cannot be disabled by a generic switch and Feature 017 MUST NOT accept a generic
  caller-selected settings dispatch.

### Wallet, KYC and withdrawal

- **FR-029:** The wallet MUST remain an earn-and-withdraw projection; it MUST NOT expose a spendable Ever Now
  balance, internal transfer, buyer top-up, or cross-purchase reuse.
- **FR-030:** Wallet totals MUST reconcile canonical ledger entries with provider state and MUST surface
  mismatch rather than hide or self-correct it.
- **FR-031:** Withdrawal eligibility MUST be a typed capability including rail, corridor, KYC, amount,
  risk/legal holds, negative balance, availability, fee, next action and policy version.
  - **Amendment (D91; D92)**: the KYC/tier facts inside this capability are ruled — tier 0 Express KYC (window close + 48–72 h), tier 1 Ever Now-funded Stripe Identity offered after the first SETTLED sale (window close + 0–24 h), tier 2 at 5 clean settled sales / no disputes / 30-day account (window close + 0, every block size); automatic one-tier demotion on a seller-side refusal rate exists as machinery with its threshold unset (D96 §4).
- **FR-032:** KYC handoff MUST use hosted provider UI and store only provider references/status permitted
  by policy; no identity documents may transit Ever Now application logs or exports.
- **FR-033:** Withdrawal MUST remain unavailable until Feature 010 publishes a reciprocal typed admission
  contract. Once published, submission MUST create/reuse exactly one Feature 010 operation and preserve
  its exact operation kind/correlation; provider dispatch, provider outcome, application and ledger truth
  remain orthogonal and Feature 017 owns no withdrawal lifecycle row.
- **FR-034:** Payout frequency and fee selection MUST be corridor/policy-versioned and fail closed while
  product/legal numbers are unresolved.
  - **Amendment (D91 c; D92)**: the fee number is ruled — Instant Payouts are FREE to the seller at launch, Ever Now absorbs the 1.5% as configuration and the copy says "free at launch"; release timing is refusal-window close plus tier guard, never "transfer at win". Ordinary batching frequency and minimum/maximum amounts remain unresolved and still fail closed.
- **FR-035:** Per D77, Connect Express MUST be the only outward-money rail, with a protected real-provider
  test before enabling each corridor. The facilitated adapter MUST remain behind its parameter but return
  a permanent mode-naming refusal before every outward provider call. Its real-call-path negative MUST be
  paired with a known-good Connect Express control; fake-rail green MUST NOT enable withdrawal.

### Agent operator controls

- **FR-036:** Agent capabilities MUST be derived from Feature 011 and displayed with accountable operator,
  legal/funding principal, scopes, caps, approval threshold and policy generation.
  - **Amendment (D96 §2; D98 §2; D93 c)**: caps have NO defaults — the console must require the Operator to set per-Bid and per-day maxima (suggest, never pre-fill) before any agent credential is issued; the ceiling offered scales with what the payment method has cleared; the approval threshold is optional.
- **FR-037:** Only canonical operator authority may create, rotate, revoke or lower/raise caps; an agent
  credential cannot manage its own authority.
  - **Amendment (D96 §2; D98 §2)**: raising a cap is bounded above by the cleared-history ceiling; a cap may never be left unset for a credentialed agent.
- **FR-038:** The kill switch MUST revoke future admission atomically and record the exact boundary between
  refused, unexecuted, dispatched and ambiguous in-flight actions.
- **FR-039:** The operator log MUST be append-only, cursor-paginated and redacted; it MUST include action,
  actor, authority generation, idempotency identity, outcome class and timestamps without secrets.
- **FR-040:** Approval MUST resume only the same immutable intent and payload; edited payload or expired
  authority requires a new intent.

### Export, recovery and offboarding

- **FR-041:** Recovery authentication remains Feature 007-owned. The pinned Feature 007 contract does not
  define reauthentication, so export download/admission, closure execution, authority widening and any
  other reauthentication-dependent operation MUST return a typed unavailable result with zero mutation
  until a reciprocal Feature 007 interface is published; Feature 017 MUST NOT invent a proof, header,
  cookie, token, bearer, recovery code or grant hop.
- **FR-042:** Export MUST be a durable state machine: requested, assembling, ready, expired, failed,
  cancelled, with stable idempotency and retry evidence.
- **FR-043:** Export manifests MUST list schema/policy version, generated time, sections, row counts,
  per-file digest, omissions and retained-but-not-exported categories.
- **FR-044:** Downloads MUST require a current session plus ruled reauthentication, be single-account,
  private/no-store, bounded-expiry, non-guessable, and revocable without exposing storage URLs.
- **FR-045:** Closure preflight MUST be non-mutating and return typed blockers from every owning feature.
  - **Amendment (D107, D109):** the participants include Feature 021 assistant conversations
    (once history exists) and Feature 027 uploads. Preflight reports uploads under a retention hold as
    retained-until-date, not as blockers and not as deleted.
- **FR-046:** Closure execution MUST be durable, resumable and monotonic; retries cannot repeat provider
  cancellation, notification, credential revocation, or pseudonymization effects.
- **FR-047:** Closure MUST revoke sessions/API keys/agent mandates and disable new marketplace actions at a
  declared point before destructive cleanup, while preserving required reconciliation access.
  - **Amendment (D107, D109):** destructive cleanup hides and purges assistant conversations,
    chat attachments and (under a Feature 027 proposal) the live avatar object where it has a Feature 027
    uploads row, all **with no retention hold**; it does not claim to remove an avatar stored before
    Feature 027 or any mirror copy, which wait on GATE-027-07. It MUST NOT hide, purge or detach an
    upload whose
    `retention_hold = evidence` before its `purge_after`; those files stay sealed and readable only under
    D82's evidence-review scope until Feature 027's purge job removes them (READING, D109 item 6).
- **FR-048:** Feature 012 MUST authoritatively resolve legal-package applicability, publication,
  acceptance/receipt and counsel-approved retention/hold policy before each affected lifecycle action.
  GATE-017-05 may only map ruled classes into lifecycle presentation/stages; it MUST NOT substitute a
  current-package shortcut or invent legal policy. Missing or stale policy blocks affected stages.
- **FR-049:** External credential/webhook/provider cleanup MUST record dispatch, confirmation, ambiguity,
  retry and manual-recovery state separately.
- **FR-050:** Support remedies MUST be least-privilege owner actions. Notification/queue delivery remains
  Feature 019-owned; authority and staff capability remains Feature 011-owned. Dashboard code cannot
  silently override closure/payment/credential/account standing or treat account suspension authority as
  retired-handle release authority.

### Quality and evidence

- **FR-051:** Keyboard, screen-reader, reduced-motion, 200% zoom, 320 CSS-pixel width and touch-target
  acceptance MUST cover every panel and modal.
- **FR-052:** A deterministic corpus MUST contain exactly the named 100,000-row high-cardinality relations
  in the evidence schema, with seed/generator/digest/distribution, and MUST prove bounded overview,
  attention, activity, sales, purchases, wallet and export queries using named plans and approved
  thresholds.
- **FR-053:** Normal and launch-auth browser postures MUST exercise the same reviewed journey manifest;
  skipped, filtered, missing or merely listed tests fail evidence validation.
- **FR-054:** Logs, telemetry, HTML, browser storage and uploaded artifacts MUST contain no session bearer,
  API key, KYC document, raw provider credential, full payment instrument, export download secret or
  unredacted third-party contact.
- **FR-055:** Launch requires exact-SHA terminal-success named CI gates, exact reviewed journey/result IDs
  in normal and launch-auth postures, exact named 100k corpus/plans/performance measurements, mutation
  controls, a digest-bound dependency snapshot with `implementation_ready=true` and zero blockers, and
  protected provider evidence for every enabled external effect. Missing, duplicate,
  skipped, filtered, pending, stale-SHA or fabricated evidence fails closed.
- **FR-056:** Seller appeal evidence projected or linked from the dashboard MUST be Feature 015-owned
  free text, URLs (D87) and evidence files (D109 item 4). Feature 017 MUST provide no upload route,
  multipart route, binary store, scanner or blob retention policy of its own: a dashboard evidence
  control, once Feature 027 is approved and mounted, calls Feature 027's upload route and passes upload
  ids to Feature 015's evidence action. Each link preserves the URL exactly as given and server
  submission timestamp and is always labelled an unverified seller assertion. The lifecycle evidence
  field `security.appeal_upload_surfaces` (const 0) counts, with that approval, upload surfaces that
  bypass Feature 027, which must stay 0. Buyer evidence files stay absent until their flow is ruled. A
  Feature 015 contract that predates D87 blocks this surface until republished.
- **FR-057:** Per D88, public retired-handle projection MUST be reason-free `410`, `noindex`, absent from
  sitemap, and distinct from reserved/unclaimed `404`. Release MUST be a separately named, audited,
  staff-only Feature 011 capability with no automatic path and no relation to account suspension. Until
  Feature 007 publishes the reciprocal release port plus approved reauthentication and Feature 018
  publishes its retired/reissued projection, release and affected lifecycle actions remain unavailable.
  Feature 011's committed action/capability contract is imported, not recreated. A reissued handle inherits
  no identity, history, feedback, rank, sales or cache metadata.
- **FR-058:** Implementation and evidence MUST validate `contracts/dependency-pins.json` against the exact
  dependency HEAD, contract path and SHA-256 for Features 007/009/010/011/012/015/018/019. Dirty,
  unpublished, missing or drifted dependencies remain explicit blockers; a stale copied schema or
  prose-only compatibility claim cannot pass.

## 6. Success criteria

- **SC-001:** An authorized first render exposes all current attention kinds and every child section from
  one versioned projection with zero cross-account records in 100k-account isolation tests.
- **SC-002:** Two stale tabs racing every mutable setting yield one accepted compare-and-set and one exact
  conflict with zero silent overwrite.
- **SC-003:** Every reachable money-state tuple maps to one approved copy key; mutation tests reject any
  “paid”, “sent”, “returned”, or “available” copy before its required evidence.
- **SC-004:** Duplicate withdrawal/export/closure requests create one logical operation and at most one
  external effect per effect key across crash/retry/ambiguous-response tests.
- **SC-005:** Every unauthorized, body-identity, cross-account, dead-session, CSRF and stale-authority
  attempt has zero domain, ledger, provider, credential, closure and outbox mutation.
- **SC-006:** The 100k-each dataset meets approved p95/p99 query and browser budgets with no unbounded
  scan, N+1 provider call, shared-cache leak or hidden pagination truncation.
- **SC-007:** Every dashboard route scores 100 accessibility in the launch Lighthouse matrix and passes
  keyboard/screen-reader/zoom/touch assertions.
- **SC-008:** Stream loss, provider ambiguity and partial external cleanup each render honest degraded
  state plus an actionable recovery path without optimistic finality.
- **SC-009:** Export integrity verification detects removed, added, reordered or modified files and the
  manifest accounts for every included/omitted category.
- **SC-010:** Closure preflight and execution preserve every active obligation/hold; no completed closure
  leaves a live session, agent/API credential, actionable listing, orphan webhook or unexplained provider
  reference.
- **SC-011:** Exact journey IDs match the reviewed manifest in both postures with zero skipped, absent,
  interrupted or filtered results.
- **SC-012:** A clean self-host install degrades unavailable external rails to disabled truthful controls
  while the rest of the dashboard remains usable.
- **SC-013:** Surgical mutation fixtures prove blocked dependencies, missing/duplicate/unresolved decisions, changed corpus identity,
  skipped journeys, pending CI, stale exact-SHA attestation, failed performance and false provider posture
  are rejected, while the conditional no-provider self-host posture remains valid.
- **SC-014:** Browser/API/public projection tests prove reserved `404` versus retired reason-free `410`,
  sitemap omission, no automatic release, staff-release separation and zero inherited identity/history
  after deliberate reissue.
- **SC-015:** An exact dependency drift probe fails on any changed HEAD/path/digest or unpublished required
  contract and leaves withdrawal, reauthentication-dependent authority, D87 appeal evidence,
  retired-handle release and public-profile writes unavailable.
  - **Note (D109):** "D87 appeal evidence" here means the Feature 015 evidence action, including its
    Feature 027 file ids.

## 7. Product/legal gates

These are decisions, not implementation defaults:

1. **GATE-017-01 — Closure reversal:** whether closure has a cooling-off period, its duration, and which
   stages are reversible.
   - **Still open — not ruled**.
2. **GATE-017-02 — Export:** format, categories, portability scope, delivery expiry and reauthentication.
   - **Still open — not ruled**.
3. **D77 — Rail posture (ruled):** Connect Express is the sole outward-money rail; D2 stands, and the
   facilitated adapter remains built but permanently refuses every outward call.
   - Unchanged (D77).
4. **GATE-017-03 — Payout tiers:** thresholds, corridors, frequency, fees, minimum/maximum and holds.
   - **Partially resolved by D91, D92 and D72 §2.3/2.5**: thresholds (tier 1 = Ever Now-funded ID check after first settled sale; tier 2 = 5 clean settled sales, no disputes, 30-day account), timing (guards from refusal-window close: +48–72 h / +0–24 h / +0), fees (Instant Payouts free to the seller, Ever Now absorbs 1.5%), corridors (USD, gateway self-serve regions) and demotion (automatic, one tier, threshold unset — D96 §4) are ruled. **Still open — not ruled**: minimum/maximum withdrawal amounts, ordinary batching frequency, holds beyond the tier guards. D92 sets D72 §2.5's hold basis to window close + 48–72 h.
5. **GATE-017-04 — Notification defaults:** mutable categories and mandatory security/legal/transactional
   delivery.
   - **Still open — not ruled**.
6. **GATE-017-05 — Lifecycle retention presentation:** mapping of Feature 012/counsel-approved legal,
   financial, fraud, dispute and audit classes into lifecycle stages/access; it cannot decide law.
   - **With counsel under D81**: dispute evidence is URLs plus free text (D78 §6/D87) and evidence files, held and purged 180 days after resolution (D109; owner's number, counsel reviews it). What "resolution" means is open; class periods remain counsel's.
7. **GATE-017-06 — Support remedies:** which staff roles may pause, restore or unblock lifecycle stages.
   - **Partially resolved by D82, D88, D96 §3 and D97 §1**: staff authority is exact capability scopes (never a role/boolean), each implied by none — retired-handle release, reserved-slug release (categories 3/4 only), evidence review, appeal ruling, refund, ledger read — and scope holders need TOTP plus a shorter TTL. **Still open — not ruled**: which scope may pause, restore or unblock lifecycle stages.
8. **GATE-017-07 — Operator caps:** default caps, approval thresholds, notification timing and emergency
   controls.
   - **Partially resolved by D96 §2, D98 §2 and D93 (c)**: there are NO default caps — the Operator must explicitly set per-Bid and per-day maxima before any agent credential is issued; the ceiling scales with cleared payment history; the human-approval threshold is optional. **Still open — not ruled**: notification timing and emergency controls.
9. **GATE-017-08 — Performance budgets:** exact API/query/browser p95/p99, rows/buffers/payload and
   measurement-run thresholds. Recorded measurements do not satisfy launch until this gate is ruled.
   - **Still open — not ruled**.
10. **D87, D109 — Appeal evidence (ruled):** free text plus URL-as-given, recorded with submission time and
    always unverified (D87); evidence files from buyers and sellers are allowed and purged 180 days after
    resolution (D109).
    - Retention wording rides with counsel (D81).
11. **D88 — Retired handles (ruled):** reason-free public `410`, sitemap omission, distinct audited
    staff-only release, no automatic release, and no inherited identity/history on reissue.
    - **D96 §3**: the same staff capability holders may also release a RESERVED slug of D84 category 3 (with evidence of the right) or 4 — never categories 1 or 2.

Every unresolved gate is represented as an unavailable typed capability. It is never filled with a
plausible number or policy invented by implementation.

## 8. Out of scope

- Public profile rendering/share assets (Feature 018).
- Provider selection or payment/refund/payout implementation (Feature 010).
- Fulfilment/refusal/appeal/feedback rules (Feature 015).
- New authentication/continuation/session tokens (Feature 007).
- File upload, binary evidence storage/scanning, or content mirroring: Feature 027 owns upload storage,
  scanning and purge (D109).
- Defining a local staff retired-handle release action, Feature 007 handle writer, or public profile state
  machine; Feature 011's committed action/capability is imported, while Features 007/018 still own the
  missing reciprocal port and projection (D88).
- Notification transport, moderation or staff queue implementation (Feature 019).
- MCP/SDK/webhook transport (Feature 020).
- A new dashboard microservice, shadow database, cache-as-truth or spendable Ever Now balance.
