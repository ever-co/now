# Feature Specification: MVP verification and release evidence gates

**Status**: Draft — reconciled against rulings D77–D100: none of those rulings revisits
D23/D24, so FR-014's D24-wording clarification and the numeric fan-out/cadence/throughput/retention thresholds
remain unruled; requirements review and approval are still required before implementation

**Input**: Define the evidence, CI, scale, recovery, and deployment contract that makes an Ever Now
feature or the MVP truthfully `VERIFIED DONE`, implementing rulings D23 and D24 without
turning a green generic workflow, internal ledger state, or a stale measurement into launch proof.

## Authority and scope

The decision log controls product semantics. This specification controls how implementation
claims are proved. It does not approve unresolved product behavior, set payment economics, or make
a simulated provider action equivalent to external money movement.

The following terms are normative:

- **E0 — Claimed**: code, a status row, screenshot, or narrative exists; not done.
- **E1 — Specified**: approved Spec Kit lifecycle and stable requirement trace exist.
- **E2 — Deterministic component**: isolated positive, negative, boundary, and known-bad controls pass.
- **E3 — Integrated state**: real PostgreSQL, migrations, transaction, ledger, jobs, outbox,
  idempotency, and concurrency behavior are proved where applicable.
- **E4 — Release-artifact journey**: a clean exact-SHA release artifact completes the user journey
  under release configuration in a real browser or equivalent public contract.
- **E5 — External, scale, and operability**: provider, full-corpus, stress, upgrade, restart,
  reconciliation, and restore evidence pass where applicable.
- **E6 — Deployed release**: the proved immutable digest is adopted and verified at the real edge.

Ordinary UI/API features require E1–E4. Money, authentication, privacy, moderation, trust, and
staff features require E1–E5. A launch or release claim requires E1–E6.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Review one feature without trusting its claim (Priority: P1)

A reviewer selects a requirement and can determine which evidence levels are satisfied, which are
missing, and which exact source and artifact the evidence covers.

**Why this priority**: D23 makes specs, documentation, and tests part of done. Without a stable
trace, test counts can hide untested requirements and stale evidence can be mistaken for current.

**Independent Test**: Supply one complete feature bundle and one bundle missing a negative control.
The complete bundle validates; the incomplete bundle fails with the exact requirement and missing
artifact named.

**Acceptance Scenarios**:

1. **Given** an approved feature spec with stable requirement IDs, **when** the evidence validator
   runs, **then** every requirement maps to implementation, positive proof, negative/control proof,
   and an immutable artifact.
2. **Given** a passing test report from a different source SHA, schema, configuration, or artifact,
   **when** it is evaluated, **then** it is marked expired and cannot satisfy the feature.
3. **Given** a skipped, retried, unselected, or absent required test, **when** the bundle is
   evaluated, **then** the relevant evidence level fails rather than being summarized as green.

---

### User Story 2 - Prove a release-shaped end-to-end journey (Priority: P1)

A buyer, seller, staff user, or agent completes a required journey against the exact release
artifact with production-shaped authentication, database, worker, and SSR behavior.

**Why this priority**: Component tests do not prove that routes, authorization, jobs, projections,
and persisted state compose into the product outcome.

**Independent Test**: Build from a clean checkout, start a fresh isolated stack with authentication
required, run one mandatory journey with zero retries, and reconcile its browser assertions to
PostgreSQL, ledger, job, outbox, and provider state.

**Acceptance Scenarios**:

1. **Given** a clean source SHA, **when** release E2E begins, **then** it consumes only artifacts
   produced by the release-build job and refuses reused `target/`, `dist/`, or an unbound image.
2. **Given** a journey that changes money or trust state, **when** it completes, **then** the domain
   row, ledger, jobs, outbox, notifications, and external-provider facts agree exactly.
3. **Given** authentication is disabled, dev credentials are exposed, readiness is false, or the
   selected provider mode differs from the manifest, **when** release E2E starts, **then** it fails
   before executing a journey.
4. **Given** a public representation and a private party representation, **when** the same domain
   event is projected, **then** the public representation contains no private identity and the
   authorized representation retains the intended facts.

---

### User Story 3 - Prove performance on a real market shape (Priority: P1)

A reviewer can reproduce query, browser, SEO, realtime fan-out, bidding, close-cadence, and soak
results against the ruled deterministic, power-law corpus rather than an empty database.

**Why this priority**: D24 states that an empty or tiny-corpus performance result is not a valid
measurement. Hot partitions and synchronized closes are the expected failure shape.

**Independent Test**: Seed a deterministic canonical corpus, assert its counts and skew, execute the
full workload matrix against the release artifact, and validate raw reports plus acceptance budgets.

**Acceptance Scenarios**:

1. **Given** the canonical seed, **when** performance work begins, **then** every entity count,
   distribution, seed, schema, source SHA, and artifact digest is recorded and validated.
2. **Given** a board, tag, profile, daily, or search query, **when** it is measured, **then** the
   actual product query has a stored `EXPLAIN (ANALYZE, BUFFERS)` plan and result-correctness check.
3. **Given** the hottest tag/profile/auction, **when** bid storms, realtime fan-out, and synchronized
   closes run concurrently, **then** the report retains raw latency, error, lock, backlog, drop,
   resync, memory, and CPU samples rather than only an average.
4. **Given** a sitemap with more than 50,000 public URLs, **when** SEO verification runs, **then** a
   sitemap index and every child sitemap are crawled and checked without leaking private records.
5. **Given** a tiny or uniform corpus, **when** the blocking scale job runs, **then** it fails with a
   corpus-contract error even if Lighthouse and query timings are otherwise green.

---

### User Story 4 - Prove installation, recovery, and deployed adoption (Priority: P2)

A self-hoster and release operator can install, restart, upgrade, back up, restore, roll back, and
verify Ever Now while preserving identity, domain, ledger, and evidence integrity.

**Why this priority**: A product that only works in a developer shell, or whose backup has never
been restored, is not operationally verified.

**Independent Test**: Start from a clean clone with no generated build output; boot the documented
compose stack; complete a representative authenticated journey; restart; upgrade a previous-release
database; restore a fresh backup into isolation; verify invariants; and compare the running digest
and runtime SHA to the promoted evidence manifest.

**Acceptance Scenarios**:

1. **Given** a clean self-host checkout and documented non-secret configuration, **when** compose
   starts, **then** PostgreSQL, migrations, API readiness, worker, and web become ready in dependency
   order and a restart preserves data.
2. **Given** a previous supported release database, **when** the current release starts, **then**
   every committed migration applies once, the schema matches the expected normalized form, and
   forbidden destructive DDL is rejected.
3. **Given** a recent backup, **when** it is restored into an isolated target, **then** identity,
   domain counts, ledger balance/hash, and sampled user journeys pass and measured RPO/RTO are saved.
4. **Given** a promoted environment, **when** deployment verification runs, **then** registry,
   GitOps, workload image ID, runtime SHA, migration, real-edge smoke, and soak all name the same
   immutable artifact; otherwise promotion fails.

---

### User Story 5 - Fail closed across every required gate (Priority: P1)

A release owner sees one unambiguous aggregate result that cannot become green by skipping,
cancelling, conditionally bypassing, or silently omitting a required lane.

**Why this priority**: A conventional aggregate that checks only explicit failures treats skipped
or cancelled evidence as success and creates false launch confidence.

**Independent Test**: Run the aggregator against synthetic job-result matrices. Only a matrix in
which every required result equals `success` may pass.

**Acceptance Scenarios**:

1. **Given** all required jobs succeed, **when** aggregation runs, **then** the release gate passes.
2. **Given** any required job is failed, skipped, cancelled, timed out, absent, or still pending,
   **when** aggregation runs, **then** it fails and names the lane.
3. **Given** an external credential is unavailable, **when** a blocking external-provider lane is
   selected, **then** it reports unavailable and fails; it never exits successfully without testing.

### Edge Cases

- A source commit changes after an evidence bundle was produced.
- A dependency or migration changes without an application-source change.
- The same test name appears in multiple suites or a runner reports success with zero selected tests.
- A provider succeeds before the worker records the response, or a webhook arrives twice/out of order.
- The corpus has the right total counts but lacks the ruled power-law hot partitions.
- A Lighthouse route is a 404, redirect, empty fixture, or authenticated page served anonymously.
- A backup object exists but is empty, stale, encrypted with unavailable keys, or cannot be restored.
- A deployment tag points at a different digest than the build manifest.
- A public HTML, JSON, Markdown, event, mail, OG, log, metric, or export projection leaks a party ID.
- A ruling changes; all dependent evidence becomes expired until the spec and trace are updated.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: Every feature MUST have one canonical root `specs/<number>-<name>/` lifecycle containing
  `spec.md` and `plan.md` before implementation is accepted.
- **FR-002**: The lifecycle MUST preserve unresolved decisions as explicit clarification
  blockers; an engineering default MUST NOT be represented as an approved requirement.
- **FR-003**: Every normative requirement MUST have a stable ID and map to code/documentation,
  positive proof, negative or known-bad control, and evidence artifact.
- **FR-004**: Evidence MUST be bound to source SHA, clean-tree result, release artifact or image
  digest, schema and migration hashes, configuration posture, workflow/run, UTC time, and tool versions.
- **FR-005**: The validator MUST expire evidence when any bound input or controlling ruling changes.
- **FR-006**: Test manifests MUST record selected, executed, passed, failed, skipped, and retried counts;
  a blocking suite MUST have no unexplained skips, no retries, and at least one selected test.
- **FR-007**: Release E2E MUST use a clean exact-SHA release build, real PostgreSQL and migrations,
  production SSR, API and worker, authentication required, zero Playwright retries, and controlled
  test-only mail and clock facilities.
- **FR-008**: Release E2E MUST NOT reuse existing `target/`, `dist/`, database, or mutable image-tag output.
- **FR-009**: Money/trust journeys MUST reconcile domain, ledger, job, outbox, notification, and
  external-provider states; simulated and real-provider facts MUST remain separately labelled.
- **FR-010**: Money tests MUST cover deterministic arithmetic, exact replay, conflicting idempotency
  reuse, same-entity and cross-entity concurrency, cross-plugin keys, crash boundaries, and zero-sum invariants.
- **FR-011**: Privacy tests MUST cover every public representation and include an authorized positive
  control so absence cannot pass because the underlying fact was never produced.
- **FR-012**: The canonical scale corpus MUST use deterministic seeded generation and record all entity
  counts and power-law distribution statistics before any blocking measurement.
- **FR-013**: The adopted D24 corpus MUST include approximately 100,000 profiles, 5,000 tags,
  250,000 rank claims, 500,000 bids/auction rows, and matching event history.
- **FR-014**: The phrase “100,000+ records of every kind” versus D24's adopted 5,000-tag plan MUST be
  resolved before the corpus gate is finalized. `[NEEDS CLARIFICATION: D24 wording]`
  - **Still open — not ruled**: no ruling in D77–D100 revisits D24's corpus wording; D24's adopted figures in FR-013 stand until a ruling on the "100,000+ records of every kind" phrase. (D99 §2 / D100 seed 30 live starter tags — production seed data, not the scale corpus.)
- **FR-015**: Scale evidence MUST cover actual board, tag, profile, daily, and search queries; busiest
  public routes; >50,000-URL sitemap indexing; hot-auction and distributed bid storms; realtime
  fan-out; configurable closes/second concurrent with synchronized daily close; and restart soak.
- **FR-016**: Every database measurement MUST store raw query plans and raw samples, plus runner
  hardware, seed, schema, SHA, artifact digest, and concurrent workload description.
- **FR-017**: Browser evidence MUST run every public route class on mobile and desktop, store three
  raw Lighthouse runs plus median, verify server-rendered content without JavaScript, and enforce
  performance, accessibility, SEO, best-practice, Core Web Vitals, and byte budgets.
- **FR-018**: Numeric concurrency, fan-out, cadence, and throughput pass thresholds that are not in
  the decision log MUST remain measurement targets, not launch gates, until approved.
- **FR-019**: CI MUST provide separate blocking lanes for specification/docs, static checks, unit
  contracts, database/money integration, migration safety, release build, auth-required E2E,
  scale/performance, rail contract, security/supply chain, self-host, and aggregate verification.
- **FR-020**: Real Stripe test-mode verification MUST exercise the durable worker/provider path,
  signed webhooks, SCA, capture, refund/release, transfer/payout where supported, duplicate/out-of-order
  delivery, crash ambiguity, reconciliation, and sanitized evidence; missing credentials MUST NOT pass.
- **FR-021**: Self-host verification MUST boot the documented application plus PostgreSQL from a clean
  checkout, prove readiness and restart persistence, and use the same immutable artifacts as deployment.
- **FR-022**: Migration verification MUST cover empty and previous-supported-release databases,
  migration hash immutability, normalized schema comparison, concurrency, and forbidden destructive DDL.
- **FR-023**: Restore verification MUST prove that a recent backup exists at its destination, restore
  it into isolation, verify ledger and domain integrity, run sampled journeys, and record RPO/RTO.
- **FR-024**: Deployment verification MUST prove immutable digest adoption, migration completion,
  runtime source SHA, real-edge smoke, rolling-restart behavior, and soak in develop, stage, then production.
- **FR-025**: The final aggregate MUST run regardless of upstream result and pass only when every
  required lane result equals exactly `success`; skipped, cancelled, timed-out, absent, or pending is failure.
- **FR-026**: Each evidence artifact MUST be secret-safe and MUST NOT contain raw credentials, login
  tokens, card data, provider secrets, or unredacted private party identifiers.
- **FR-027**: Existing off-path `.specify/specs/` material MUST be preserved as historical input until
  its requirements are reconciled into canonical specs; migration MUST be additive and reviewable.
- **FR-028**: No feature MAY be described as `VERIFIED DONE` or released when any required evidence
  level, controlling clarification, or invariant is missing.

### Key Entities

- **FeatureEvidence**: Immutable claim for one feature, source, artifact, configuration, and attained level.
- **RequirementTrace**: One stable requirement mapped to implementation and positive/negative proof.
- **TestManifest**: Exact suite selection and outcome cardinalities, commands, environment, and reports.
- **CorpusManifest**: Deterministic seed, entity counts, distribution/hot-partition statistics, and schema.
- **StateInvariantReport**: Domain, ledger, job, outbox, notification, and provider reconciliation facts.
- **DeploymentEvidence**: Registry, GitOps, runtime, migration, edge, soak, and rollback identity.
- **EvidenceBundle**: Immutable directory or artifact that composes the entities above and raw reports.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: 100% of normative requirements in a claimed feature appear exactly once in a validated
  trace and have positive plus negative/control proof.
- **SC-002**: A stale-SHA, wrong-digest, wrong-schema, auth-open, reused-build, zero-test, skipped-job,
  or missing-provider negative fixture fails the gate deterministically.
- **SC-003**: Every mandatory MVP money/trust journey completes under release E2E with zero retries and
  reconciles to one balanced, idempotent domain/ledger/job/outbox/provider result.
- **SC-004**: The canonical corpus count and skew contract is checked before measurement; 100% of actual
  board/tag/profile/daily/search queries and public route classes have stored raw evidence.
- **SC-005**: Sitemap verification exercises more than 50,000 public URLs through an index and reports
  zero missing, duplicate-canonical, private, or unreachable URLs.
- **SC-006**: Clean self-host install, restart, previous-release upgrade, isolated restore, and rollback
  rehearsals complete with no ledger imbalance or lost committed domain state.
- **SC-007**: The aggregate passes for an all-success job matrix and fails for every single-lane
  failed/skipped/cancelled/timed-out/absent mutation fixture.
- **SC-008**: A released environment reports the exact immutable image digest and source SHA from the
  accepted bundle at registry, GitOps, workload runtime, and real edge.

## Assumptions and dependencies

- D23 and D24 are approved rulings; this spec does not reopen them.
- Product-specific journeys remain blocked by their own unresolved decisions.
- CI credentials and external provider test accounts are configured outside source control.
- Develop, stage, and production promotion remains one-way; this spec does not authorize promotion.
- Evidence retention duration and numeric fan-out/cadence/throughput launch thresholds require
  separate approval/operations decisions and are not silently defaulted here.
  - **Partly ruled by D109**: dispute evidence files are purged 180 days after resolution (resolution OPEN; counsel reviews).
  - **Still open — not ruled**: every other evidence-retention period (D78 §6/D87/D81 leave retention with counsel) and every fan-out/cadence/throughput threshold.
