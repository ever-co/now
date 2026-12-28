# Feature Specification: Legal Publication and Transaction-Bound Consent

**Status**: Draft. The rulings that settle part of a gate are noted under that gate. The published legal
pages carry only what the product does today; publication of this feature's signed set waits for legal
review (D81, D101, D112). The D79/D86/D89/D93 disclosure content sits beside FR-069.

**Input**: Roadmap Feature 012; D66/D72/D74 and related product rulings; the draft legal corpus;
the payment-creates-the-account ruling; the post-slot auto-release/auto-refund/appeal ruling; the
D2/facilitated-custody conflict; and direct inspection of current
web, API, auth, ledger, outbox, and money schemas.

## Decision and Evidence Discipline

This specification is an engineering contract, not legal advice. It deliberately separates three
classes of statement:

1. **Confirmed repository fact** — observed in the reviewed branch or a ratified product decision.
2. **Ruling or counsel decision** — binding only where a ruling or qualified counsel has actually made it; unresolved rulings are explicit launch gates.
3. **Proposed implementation** — the smallest design that satisfies the confirmed facts and rulings.
   A proposal does not silently settle a legal, tax, market, retention, or identity question.

Where they disagree, the ratified decision log wins over research and derived docs. A later signed
legal approval wins over draft prose, but cannot rewrite historic publication or consent evidence.

## Confirmed Baseline

- The four launch documents are drafted but marked `NOT published`: Terms of Service, Privacy
  Policy, Content & Acceptable Use Policy, and Refund & Cancellation Policy. They still contain
  placeholders and counsel-attention lists.
- The current `/tos` and `/privacy` pages are abbreviated, hard-coded draft `#v1` pages with
  `noindex`; they are not generated from the complete corpus.
- The current database has no legal-document, package, applicability, consent, or legal-evidence
  tables. Current money mutations do not persist the accepted Terms/Privacy version.
- Current claim and bid handlers can apply domain, ledger, and outbox effects in one PostgreSQL
  transaction. Current code does not yet execute a real provider charge in those handlers.
- Every ledger entry already requires `platform_entity`; D66 fixes the launch merchant of record as
  Ever Technologies LTD and requires the entity in force at the time to survive in historical
  money, receipt, invoice, and Terms evidence.
- D72 requires amount and currency together and restricts launch seller geography to supported
  provider regions. D74 requires the legal set before payment, separate express withdrawal
  handling where applicable, and WCAG 2.2 AA.
- The payment-creates-the-account ruling permits signed-out money initiation and collects e-mail at the
  payment step. An e-mail already attached to an account starts no provider charge; the public
  response remains neutral and the mailbox receives the login continuation. A new e-mail creates
  an account only after provider-confirmed payment success. Magic-link verification alone does not
  create an unknown account.
- The post-slot auto-release ruling makes `end_at` the post-slot eligibility boundary: buyer silence
  past the applicable window auto-releases money to the seller; a buyer refusal inside the window
  auto-refunds immediately without staff; a seller contest escalates to staff as an appeal. The
  window is two hours after `end_at` for blocks under eight hours and 24 hours at or above (D79); the
  abuse/counter-pressure thresholds are deliberately left unset — rates visible, no automatic sanction
  (D78 §5; D96 §4).
- Feature 007 owns canonical mailbox, login, and session primitives. Feature 009's current isolated
  package owns paid seller activation/publication eligibility only; it does not own generic buyer or
  payment execution. Feature 010's current isolated package owns the immutable `payment_operation`,
  orthogonal `provider_outcome_state`/`application_state`, execution, webhook, inspection, ambiguity,
  reconciliation, and safe projection. Feature 012 owns legal-package applicability and consent evidence
  and imports those contracts; it MUST NOT manufacture a shadow payment-operation/outcome lifecycle.
- Current D2 and wallet/API/UI language says Ever Now holds no stored value. A proposed facilitated rail would
  instead put undisbursed seller funds under Ever Now control, unlike Connect Express. That direct legal/product
  conflict is unresolved; this feature records it as GATE-006 and does not infer a custody posture.
  - **Resolved by D77**: Connect Express is the only live outward-money rail, D2 stands, and the facilitated rail stays built but permanently refuses every outward call — GATE-006 is closed.
- The current Feature 010 data model names actor, accountable operator, funding principal, delegated
  credential, mandate, cap, and approval fields, while its normative fingerprint also calls for legal-party
  identity and Feature 011 distinguishes legal buyer/seller. Their exact reciprocal field mapping is not yet
  one stable interface; CROSS-SPEC-001 must close it before Feature 012 code or schema migration.

## User Scenarios & Testing *(mandatory)*

### User Story 1 — Publish a Complete, Verifiable Legal Package (Priority: P1)

An authorized publisher promotes counsel-approved documents as one immutable package for a stated
entity, market, locale, action class, and effective interval. A customer and an auditor can later
retrieve the exact bytes, hashes, approval provenance, and package signature that applied.

**Why this priority**: No real charge or identity-bearing transaction is lawful or auditable until
the complete applicable package is published and independently verifiable.

**Independent Test**: Publish a fully approved English launch package in a disposable environment,
resolve it for a fixed action context, verify every content hash and the manifest signature, and
prove that editing any byte or applicability dimension makes verification fail.

**Acceptance Scenarios**:

1. **Given** four approved documents with complete entity data, **when** an authorized publisher
   signs and publishes their manifest, **then** one immutable package version becomes resolvable
   only for its approved entity, market, locale, audience, and action classes.
2. **Given** a draft, placeholder-bearing, unsigned, expired, withdrawn, or partially approved
   document, **when** publication is attempted, **then** publication fails before any active
   applicability changes.
3. **Given** a historic package superseded by a later package, **when** its versioned URL or
   verification input is requested, **then** the original bytes and proof remain available and no
   current configuration is substituted.

---

### User Story 2 — Consent Before Any Money or Identity Effect (Priority: P1)

A person or authorized agent sees the package selected by the server for the exact proposed action,
provides each required acceptance or waiver separately, and receives a receipt. No provider,
domain, ledger, or general outbox effect can occur first.

**Why this priority**: A checkbox that is not bound to the exact package, actor, action, amount,
currency, entity, market, and locale cannot prove what was accepted.

**Independent Test**: Race accepted, stale, altered, duplicate, and missing consent submissions for
one money action and prove that only the valid request records one receipt and creates at most one
Feature 010 payment operation; every refused request has zero provider/domain/ledger/general-outbox delta.

**Acceptance Scenarios**:

1. **Given** a displayed server-issued package challenge, **when** all required assents are submitted
   with the unchanged action fingerprint and idempotency key, **then** the acceptance receipt and
   durable Feature 010 payment operation binding commit together before its worker may contact the provider.
2. **Given** a client-supplied entity, market, locale, document list, version, effective time, or
   action class that disagrees with trusted server context, **when** the action is submitted,
   **then** the request fails closed and creates no effect.
3. **Given** the same idempotency key and same action fingerprint, **when** the client retries after
   a lost response, **then** it receives the same package/receipt/outcome and does not create a
   second acceptance, provider call, account, ledger entry, domain mutation, or event.

---

### User Story 3 — Signed-Out Payment Without an Account Oracle (Priority: P1)

A signed-out person supplies an e-mail at the payment step after seeing the applicable legal
package. The synchronous response does not disclose whether the mailbox already has an account.
The existing-account branch does not charge; the new-account branch creates the account only after
durable provider-confirmed success.

**Why this priority**: This is an explicit ruling and is the boundary where consent, identity,
payment, enumeration resistance, and failure recovery meet.

**Independent Test**: Submit indistinguishable known and unknown canonical mailboxes through the
same protected entry point and compare public status, schema, headers, copy, observable timing
envelope, and rate-limit behavior. Confirm the known mailbox has only legal evidence plus the
allowed login-continuation mail effect, while the unknown mailbox has no account until provider
success and exactly one account afterward.

**Acceptance Scenarios**:

1. **Given** an e-mail already attached to an account, **when** a signed-out payment is initiated,
   **then** no payment operation/provider call, domain mutation, ledger entry, or event is created; only the
   bound legal evidence and generic mailbox-controlled login continuation may commit.
2. **Given** a new e-mail and valid consent, **when** the provider durably confirms success, **then**
   account birth and the post-payment domain/ledger/outbox effects commit exactly once after that
   success.
3. **Given** an unknown provider outcome, **when** the local call times out, **then** no account is
   born and no success-domain/ledger/outbox effect is guessed; reconciliation by the same provider
   idempotency identity may finalize later exactly once.
4. **Given** abusive enumeration or card-testing traffic, **when** limits are exceeded, **then**
   neutral refusal/retry behavior applies without revealing account existence or starting a charge.

---

### User Story 4 — Re-consent, Withdrawal Waivers, and Age Boundaries (Priority: P1)

A returning actor is challenged only when the applicable package requires a new legal act. A
consumer receives a separate, un-pre-ticked withdrawal request only when counsel-approved rules say
it applies. A person whose age eligibility cannot be established is stopped before provider or
identity effects.

**Why this priority**: Treating continued use, a privacy notice, an acceptance, and a statutory
waiver as one checkbox is both inaccurate and impossible to audit.

**Independent Test**: Activate a material successor package, preserve an in-flight action on its
original package, and prove a new action is blocked pending re-consent; exercise applicable and
non-applicable waiver matrices and both sides of the age boundary.

**Acceptance Scenarios**:

1. **Given** a package change classified as requiring re-consent, **when** an actor attempts a new
   covered mutation, **then** the server refuses with the exact successor package until fresh
   consent is recorded; historical transactions remain bound to their original package.
2. **Given** a withdrawal waiver is required, **when** its separate affirmative act is missing or
   bundled with general Terms acceptance, **then** the money action is refused before provider
   effect.
3. **Given** the action/market does not lawfully require a waiver, **when** the package resolves,
   **then** no waiver is requested or falsely recorded.
4. **Given** the approved age rule is unmet or unresolved for the actor, **when** a covered action is
   attempted, **then** the action fails closed without treating card possession or deferred seller
   KYC as proof of age.
5. **Given** a purchased slot reaches its recorded `end_at`, **when** the approved post-slot window
   elapses in silence, **then** release occurs under the exact package accepted for that purchase;
   **when** the buyer refuses inside the window, **then** the approved refund executes immediately
   without staff, and a later seller contest opens only the staff appeal path.

---

### User Story 5 — One Legal Contract Across Human and Agent Surfaces (Priority: P2)

The browser, REST API, embedded assistant, and MCP expose the same server-resolved package and
submit the same typed acceptance. An agent can act only for its operator; it cannot invent consent,
waive rights, or widen its own mandate.

**Why this priority**: Four separate legal implementations would drift, and agent purchases are
money actions for which the operator is the legal buyer.

**Independent Test**: Replay one canonical action fixture through all four adapters and assert equal
package id, manifest digest, assent requirements, action fingerprint, entity, market, locale,
currency, fee disclosure, and terminal semantics.

**Acceptance Scenarios**:

1. **Given** identical trusted action context, **when** each surface asks what applies, **then** all
   receive the same package and no adapter can override applicability.
2. **Given** an agent action inside a valid operator mandate, **when** consent is needed, **then** the
   evidence identifies the operator as legal principal and the agent key/tool call as initiator.
3. **Given** no valid operator acceptance or approval above a configured threshold, **when** an agent
   submits a money action, **then** it receives a structured consent/approval-required outcome and
   no provider/domain/ledger/outbox effect occurs.

---

### User Story 6 — Verify History and Roll Back Safely (Priority: P2)

An auditor verifies large volumes of packages and receipts offline from retained artifacts. An
operator can stop a defective current package or restore a previously approved package for new
actions without changing what historic actors accepted.

**Why this priority**: Legal evidence is valuable only if it remains independently checkable after
entity, locale, provider, key, or document changes.

**Independent Test**: Verify at least 100,000 packages, document versions, and consent receipts;
tamper with one field in each proof layer; rotate a signing key; withdraw the current package; and
activate a prior approved set prospectively while preserving every historic result.

**Acceptance Scenarios**:

1. **Given** retained canonical bytes, manifests, signatures, keys, receipts, and action facts,
   **when** offline verification runs, **then** it reports deterministic valid/invalid/revoked-key/
   missing-artifact reasons without mutating production data.
2. **Given** a defective current package, **when** an authorized operator withdraws it, **then** new
   covered actions fail closed until another approved package is activated; historic retrieval and
   verification continue.
3. **Given** a signing-key rotation, **when** old evidence is verified, **then** the historical public
   key and its validity/revocation metadata remain available and current-key substitution is
   impossible.

### Edge Cases

- Two package activations race for overlapping applicability and effective intervals.
- Consent is accepted just before a package becomes effective, expires, is withdrawn, or is
  superseded, but the request waits on a database lock across that boundary.
- A translated document lags the canonical source version, or the requested locale lacks a
  counsel-approved fallback.
- Geo/IP, billing country, account country, provider country, and declared consumer/trader status
  disagree; no client field silently wins.
- One package contains mixed entities or a document approved for a different entity.
- A browser renders one package but submits another, changes the amount/currency/fee/action, or
  reuses a challenge for a different seller/tag/slot/identity mutation.
- General Terms are accepted but the separately required withdrawal waiver is false.
- Consent succeeds but payment-operation commit fails; an operation commits but no worker starts;
  provider reports success after a local timeout; duplicate/reordered webhooks arrive.
- Canonical mailbox lookup races account creation, case/Unicode variants, or two signed-out payments.
- A known mailbox and an unknown mailbox are subjected to different rate buckets, cache behavior,
  response lengths, redirects, or latency that would create an oracle.
- An actor crosses the approved age boundary between package display and commit.
- A package is later held legally defective; evidence must show what occurred without presenting it
  as currently valid advice or mutating history.
- A signing key expires or is compromised; historic verification distinguishes compromise time,
  key revocation, and content tampering.
- A privacy erasure request conflicts with statutory evidence retention; public identifiers are
  minimized or pseudonymized without breaking the retained legal proof.
- A self-hosted deployment has no configured provider/entity/market package; it fails closed rather
  than inheriting hosted Ever Now terms.
- A legal read succeeds while publication changes concurrently; every response is internally
  consistent to one manifest, never a mixture of versions.
- Buyer refusal arrives exactly at `end_at`, just before/at/after the approved window deadline, races
  silence release, or is replayed after refund; seller appeal races refund finalization.

## Requirements *(mandatory)*

### Functional Requirements

#### Guard and applicability

- **FR-001**: The system MUST consume Feature 011's one exhaustive, test-enforced action registry and
  closed `side_effect_class` (`read`, `non_money_write`, `money_prepare`, `money_execute`,
  `authority_write`, `staff_write`) across browser, REST, assistant, MCP, workers, webhooks, CLI, and
  administrative paths; an unclassified new mutation or adapter mismatch MUST fail CI and runtime admission.
- **FR-002**: Every registered mutation MUST pass through the same legal guard before any provider,
  domain, ledger, or outbox effect; adapters and plugins MUST NOT bypass, replace, or weaken it.
- **FR-003**: The guard MUST resolve the applicable immutable legal-package version on the server
  from trusted action facts: effective database time, platform entity, market/jurisdiction facts,
  locale, actor/principal kind, action class, side-effect class, currency, and any counsel-approved audience status.
- **FR-004**: A client MAY request a display locale or provide regulated facts through their owning
  verified flow, but MUST NOT select the controlling entity, market, package, document versions,
  legal status, or effective time for an action.
- **FR-005**: Resolution MUST return a server-issued challenge binding package id and manifest
  digest to a canonical action fingerprint, idempotency identity, assent schema, issued time, and
  expiry; any mismatch MUST fail closed.
- **FR-006**: Applicability MUST be deterministic for the same committed facts and database time,
  MUST reject zero or multiple active matches, and MUST serialize overlapping activation changes.
- **FR-007**: The package resolved on the first state-changing attempt MUST remain bound to that
  idempotent action through retries and reconciliation; current configuration MUST NOT rebind it.
- **FR-008**: Missing, draft, incomplete, unapproved, unsigned, expired, withdrawn, unverifiable, or
  locale-inapplicable packages MUST block the covered mutation before effects.

#### Signed-out payment and failure ordering

- **FR-009**: Any person MAY begin a money action while signed out and MUST supply an e-mail at the
  payment step, subject to canonicalization and protections owned by Feature 007.
- **FR-010**: The signed-out entry point MUST collect and atomically commit applicable legal acts plus
  exactly one immutable Feature 007 `identity_continuation_action_intent` binding before a provider can
  be called, while returning account-neutral public status, schema, headers, and copy. The intent uses
  Feature 007's exact clipped expiry and six status classes; it is not a second payment lifecycle.
- **FR-011**: If the canonical mailbox already belongs to an account, the system MUST create no
  Feature 010 payment operation/provider call, domain mutation, ledger entry, or general event; the only
  permitted effects are legal evidence, one unexecuted bounded action-intent binding, and the generic
  mailbox-controlled login continuation. Any later action resume reauthorizes against the authenticated
  account and frozen action.
- **FR-012**: Known- and unknown-mailbox branches MUST share externally indistinguishable admission,
  rate-limit, response, redirect, cache, and bounded timing behavior; branch-specific details MUST
  be disclosed only through control of the mailbox.
- **FR-013**: The entry point MUST enforce per-source, per-canonical-mailbox, per-device/risk, and
  aggregate velocity protections that do not expose which bucket or account fact triggered refusal.
- **FR-014**: A new mailbox MUST NOT create an account, session, handle, profile, domain object,
  ledger entry, or success event before one exact consent-correlated Feature 010 `payment_operation`
  has `kind=capture`, an immutable authenticated provider observation has advanced
  `provider_outcome_state=succeeded`, and its domain subject, amount, currency, entity, accountable/funding
  principal, receipt, package, and action fingerprint all match. Setup, onboarding, authorization,
  action-required, pending, ambiguous, simulated, or caller-asserted outcomes never qualify account birth.
- **FR-015**: After that exact qualifying capture success for a new mailbox, account birth, qualifying payment
  proof, continuation-settled state, domain mutation, ledger application, and transactional outbox rows
  MUST commit atomically and exactly once while Feature 010 advances that operation's
  `application_state` from `pending` to `applied` in the required post-provider transaction. Settlement MUST NOT
  mint a browser session; the still-live magic-link token must pass ordinary explicit verification, whose
  single consume winner creates that session.
- **FR-016**: Provider invocation MUST occur only from a durable consent-bound Feature 010
  `payment_operation` committed in a prior transaction with the immutable legal receipt/package/action
  correlations; no database transaction may remain open across a network call.
- **FR-017**: Provider timeouts and ambiguous results MUST preserve Feature 010's independent execution,
  `provider_outcome_state`, and `application_state` truth and MUST NOT guess success or failure;
  reconciliation and webhooks MUST use the same operation/provider-idempotency identity and finalize
  at most once.
- **FR-018**: If the consent transaction rolls back, no payment operation may exist; if provider
  success is durable but post-success finalization fails, retry MUST preserve the original package,
  receipt, amount, currency, entity, and action and MUST not charge again.
- **FR-019**: All domain, ledger, account-proof, and general outbox effects that logically result from
  provider success MUST retain the Feature 010 operation id, consent receipt id, and package id as
  immutable reciprocal correlation fields.

#### Document and package publication

- **FR-020**: Each legal document version MUST store a stable document id, document kind, semantic
  revision, locale, controlling source locale/version, entity scope, market scope, canonical media
  type/encoding, canonical-byte length, SHA-256 digest, status, approval provenance, publication and
  effective times, and immutable storage locator.
- **FR-021**: Published canonical bytes and their metadata MUST be append-only; corrections MUST
  create a new document version and MUST NOT update or delete the historical version.
- **FR-022**: A legal package MUST be an immutable, canonically serialized manifest naming the exact
  document versions, hashes, order, entity, market, locale, audience/action applicability, required
  legal acts, effective interval, schema version, and signing-key id.
- **FR-023**: Publication MUST compute `manifest_sha256` as SHA-256 of RFC 8785 canonical bytes for the
  manifest with both `manifest_sha256` and `signature` members omitted, then sign the exact domain-separated
  bytes `ASCII("ever-now-legal-manifest-signing-input-v1") || 0x00 || manifest_sha256_raw32` with the approved
  publication key. The detached envelope carries that payload profile and key id; current and historic
  public keys/lifecycle status remain retrievable for independent verification. Digest/signature fields
  never recursively hash themselves.
- **FR-024**: Publication MUST require separate authenticated product and counsel approvals where the
  gate matrix says both are needed, and MUST prevent the same actor from satisfying distinct roles.
- **FR-025**: The publisher MUST reject unresolved placeholders, missing support/entity details,
  incomplete required-document sets, mismatched entities/locales/markets, unapproved translations,
  overlapping applicability, and a signature made by an inactive or unauthorized key.
- **FR-026**: Versioned public URLs MUST address exact document and package versions and return
  immutable cache validators; unversioned legal URLs MUST resolve to the currently applicable
  published version without hiding the version id or digest.
- **FR-027**: A package withdrawal or rollback MUST be prospective: it may stop new resolutions or
  activate a separately approved prior set for new actions, but MUST NOT mutate historic documents,
  packages, receipts, or action bindings.
- **FR-028**: Emergency withdrawal MUST be independently authorized, reason-coded, audited, and
  fail covered actions closed until a valid package applies; it MUST NOT make historic URLs vanish.
- **FR-029**: Signing-key generation, custody, rotation, activation, expiry, compromise, and
  revocation MUST be auditable; private key material MUST never enter the database, logs, artifacts,
  client payloads, or repository.
- **FR-030**: Translation publication MUST bind each translation to an exact approved source version
  and translation review; a stale or absent translation MUST use only a counsel-approved fallback
  rule and MUST otherwise block the covered market/locale.

#### Consent and evidence

- **FR-031**: Each required legal act MUST be typed as Terms acceptance, policy acknowledgement,
  explicit consent, withdrawal waiver/acknowledgement, disclosure seen, agent mandate reference, or
  another counsel-approved kind; the system MUST NOT mislabel a privacy notice or contractual basis
  as consent.
- **FR-032**: Separate acts MUST be separately presented and recorded; withdrawal waivers and other
  express consents MUST be un-pre-ticked and MUST NOT be bundled into general Terms acceptance.
- **FR-033**: The acceptance transaction MUST store one immutable receipt containing exactly one each of
  Terms, Privacy, Acceptable Use, and Refund/Cancellation document kinds; globally unique act ids; the receipt id,
  package/manifest digest, every document id/version/digest, exact assent-copy revision, per-act
  response, actor and legal principal references, initiator/surface, canonical action fingerprint,
  idempotency identity, platform entity, market, locale, action class, Feature 011 side-effect class,
  amount/currency/fee/rail facts where
  relevant, database commit time, and schema version.
- **FR-034**: Evidence for a signed-out e-mail MUST use a purpose-separated keyed fingerprint until
  mailbox ownership is proven; raw e-mail MUST not be copied into legal evidence merely for
  convenience, and later account linkage MUST preserve the original receipt.
- **FR-035**: Network/device evidence such as IP address, user agent, or device/risk identifier MUST
  be collected only to the extent counsel and privacy review approve, with purpose, access, and
  retention recorded; absence of an optional field MUST not make otherwise valid evidence unverifiable.
- **FR-036**: Receipt creation and the first permitted durable effect MUST share one serializable
  decision boundary: Feature 010 payment-operation creation for a new payer, or legal evidence plus the explicitly
  allowed login-continuation outbox for an existing account.
- **FR-037**: A receipt MUST be append-only and uniquely constrained by action/idempotency identity;
  duplicate equivalent submissions return the original, while a conflicting fingerprint is rejected.
- **FR-038**: The server MUST validate challenge expiry and package applicability using a post-lock
  database clock sample; application clocks and client clocks MUST not authorize an expired package.
- **FR-039**: Historic action, ledger, receipt, invoice, and Feature 010 operation/provider observations MUST resolve their stored
  package/entity references, never whichever package or entity is current when read.
- **FR-040**: Access to logout, withdrawal of optional consent, privacy-right requests, legal
  documents, and support MUST not be conditioned on accepting new commercial terms; their action
  classification MUST preserve the right while recording only the lawful notice/evidence required.

#### Change, withdrawal, age, privacy, and agents

- **FR-041**: Every package change MUST carry an approved change classification stating whether it
  affects new actions only, requires notice, requires re-consent, invalidates outstanding challenges,
  or blocks in-flight actions; engineering MUST NOT infer materiality from version numbers.
- **FR-042**: Re-consent MUST apply prospectively at the next covered mutation and MUST NOT retroactively
  rewrite completed actions; an outstanding idempotent action remains on its original package unless
  its approved change classification explicitly and lawfully invalidates it.
- **FR-043**: Notice delivery, notice period, and proof of delivery/availability MUST follow the
  approved market/audience matrix and remain distinct from affirmative re-consent.
- **FR-044**: Withdrawal-waiver applicability, wording, timing, loss-of-right point, and effect on
  each rank/time action MUST come only from counsel-approved rules and be present in the package.
- **FR-045**: The system MUST evaluate an approved age-eligibility rule before covered provider or
  identity effects and MUST fail closed when required proof is absent, expired, contradictory, or
  below the boundary.
- **FR-046**: Card possession, deferred payout KYC, self-declared age, or agent status MUST NOT be
  treated as age proof unless an explicit ruling or counsel decision approves that evidence for the
  particular market and role.
- **FR-047**: An agent acceptance MUST identify the operator/legal buyer as principal, the agent key
  and tool call as initiator, and freeze one cross-feature authority snapshot: Feature 011 actor,
  accountable operator, legal buyer/seller, credential and invocation facts plus Feature 010 funding,
  delegated-credential, mandate, cap/reservation, and optional approval facts. CROSS-SPEC-001 MUST define
  the exact reciprocal field mapping before implementation; context, receipt, operation, and action
  fingerprint then preserve it without substitution. It MUST not
  allow the agent to create or broaden its own mandate, cap, funding identity, or approval.
- **FR-048**: Browser, REST, assistant, and MCP MUST use one action-layer resolver and acceptance
  contract and return semantically identical package, assent, challenge, stale, approval-required,
  and terminal outcomes.
- **FR-049**: An assistant MUST present the exact controlling disclosures and request explicit
  confirmation; model-generated prose, implied intent, a prior unrelated conversation, or tool
  invocation alone MUST not constitute consent.
- **FR-050**: Privacy and subprocessor disclosures MUST be versioned within the package, distinguish
  providers that are always used, optional, configured, or self-host-only, and describe providers
  not necessarily active as providers that “may be engaged” rather than asserting use.
- **FR-051**: A subprocessor or international-transfer change MUST carry its approved notice/
  re-consent classification and effective time; the system MUST preserve which disclosure applied
  to each receipt.
- **FR-052**: Evidence retention, archival tier, access roles, legal hold, pseudonymization, erasure
  interaction, and destruction MUST be policy-driven per evidence class and jurisdiction; no numeric
  period becomes active until counsel/approval.
- **FR-053**: Retention expiry MUST never silently cascade-delete money, ledger, package, document,
  signature, or required legal evidence; destruction MUST be authorized, auditable, and prove the
  exact records/policy applied.

#### Verification, operations, accessibility, and scale

- **FR-054**: The system MUST provide a read-only historic verifier that validates canonical bytes,
  document hashes, manifest digest/signature/key state, applicability, receipt/action binding,
  per-act evidence, and required ledger/domain/provider correlations with deterministic reason codes.
- **FR-055**: Verification MUST support an offline export containing public proof material and
  privacy-minimized references; the export MUST not require current mutable configuration or private
  signing keys.
- **FR-056**: An integrity scan MUST detect missing, duplicate, orphaned, crossed-entity, crossed-
  locale, overlapping-applicability, unreferenced-success, provider-before-consent, and effect-before-
  consent states without repairing them automatically.
- **FR-057**: Publication, activation, withdrawal, re-consent classification, signing-key changes,
  retention-policy changes, and verification runs MUST emit immutable administrative audit records
  with actor, role, reason, before/after references, and database time.
- **FR-058**: Metrics and alerts MUST cover resolution failures, missing packages, stale challenges,
  known/unknown response skew, Feature 010 payment-operation age, ambiguous provider outcomes,
  provider-outcome/application-state divergence, consent-to-provider ordering violations,
  application backlog, signature failures, and verifier findings without
  logging raw legal evidence or mailbox data.
- **FR-059**: Legal document and assent UI MUST meet WCAG 2.2 AA, including keyboard-only operation,
  visible focus, programmatic labels/descriptions, screen-reader announcement of validation errors,
  no color-only distinctions, zoom/reflow, and accessible version/download/history controls.
- **FR-060**: Required legal acts MUST remain usable without JavaScript and under assistive technology;
  retry, expiry, and changed-package states MUST preserve entered non-sensitive data while forcing the
  user to review any changed controlling text.
- **FR-061**: Legal pages MUST expose canonical HTML plus an accessible downloadable canonical
  representation, language metadata, entity identity, effective/publication dates, version id,
  document hash, package link, and historic-version navigation.
- **FR-062**: Public legal reads MUST not depend on authentication, real-time streams, provider
  availability, or mutable action state and MUST use bounded caches that cannot mix packages. Consent
  receipt reads are explicitly private: only the authenticated receipt owner or a versioned audit
  capability receives the redacted view; unknown, unauthorized, and cross-principal ids return one
  neutral private/no-store 404 projection without an existence oracle.
- **FR-063**: Resolver and receipt queries MUST be indexed and bounded at 100,000 or more records for
  each qualifying entity; no current-resolution path may scan historic documents, packages, or receipts.
- **FR-064**: Concurrency tests MUST cover same action, same mailbox, different actions, package
  activation, withdrawal, expiry across lock wait, provider webhook/reconciliation, and post-success
  finalization with deterministic barriers and zero duplicate effects.
- **FR-065**: The feature MUST use the existing PostgreSQL, Rust/axum action layer, worker, transactional
  outbox, web app, OpenAPI generation, and plugin boundaries; it MUST introduce no separate legal
  service, message broker, or second mutation implementation.
- **FR-066**: Publication signing MUST fail safely when the approved signer is unavailable; unsigned
  emergency publication is forbidden, and cached/private key material MUST not be introduced as a
  convenience fallback.
- **FR-067**: Self-hosted deployments MUST explicitly configure their own entity, markets, locale
  policy, legal corpus, approval roles, signer, and retention policy; hosted Ever Now packages MUST not
  silently apply to a different operator.
- **FR-068**: Rollout MUST begin in a no-charge posture, verify the complete Feature 011 mutation registry
  and Feature 012 legal-policy projection and
  historic baseline, canary package resolution/consent without provider calls, and only then enable
  payment operations after every product/counsel launch gate—including GATE-005 and rail-specific
  GATE-006—and rollback rehearsal pass.
- **FR-069**: Every `purchased_time.purchase` package MUST contain exactly one applicable post-slot policy,
  and every resulting purchase MUST create exactly one immutable purchased-time legal snapshot and receipt
  that disclose and bind the exact `end_at`,
  post-slot response-window rule/version, silence auto-release consequence, timely-refusal immediate
  auto-refund consequence, seller-contest staff-appeal path, refund amount/fee treatment, and the
  controlling Refund Policy/Terms versions before purchase.
  - **Ruled disclosure content (D79; D86 c.2; D89 c.4; D93 (a))**: the pre-purchase disclosure set carries the D79 window (2 h under an 8 h block, 24 h at or above), the D86 settlement-time contact-email disclosure, and D89's "the block is what you bought — no refund for unused time"; the Account Activation SKU checkout additionally discloses that it is non-refundable (D93 (a), "the consequences that follow from it being a platform charge", item 3, and D93 Consequences 3; D93 (c) is the caps section). Exact wording stays with counsel under D81.
- **FR-070**: `end_at` MUST be the server-stored eligibility boundary for the post-slot window; window
  eligibility and deadlines MUST use post-lock database time and immutable purchase facts, not client
  clocks, current listing settings, or a later legal package.
- **FR-071**: A valid buyer refusal received inside the approved window MUST atomically and idempotently
  initiate the approved immediate refund without staff adjudication; it MUST not enter or remain in a
  frozen/manual-dispute state, and silence past the window MUST auto-release exactly once.
- **FR-072**: A seller contest MUST be accepted only after/against the corresponding auto-refund and
  MUST create the staff appeal record/evidence path without delaying, cancelling, or secretly reversing
  the buyer's immediate refund; any later financial remedy requires approved appeal outcome authority.
  Legacy `POST /v1/slots/{id}/resolve` MUST remain a gated 410 compatibility tombstone with zero mutation;
  staff may act only on a durable seller appeal through the fixed appeal-decision operation, which cannot
  directly make a first-instance or unapproved money decision.
- **FR-073**: Refusal/appeal abuse detection, velocity/counter-pressure thresholds, evidence demands,
  consequences, and automated restrictions MUST remain disabled or fail closed until explicit owner/
  counsel approval; engineering MUST NOT invent numeric thresholds from research or development data.

### Mutation Ordering Contract

The proposed implementation uses two database transactions around the unavoidable external provider
call. This is not a distributed-transaction claim.

1. **Pre-provider transaction**: acquire action/idempotency and canonical-mailbox locks; sample the
   database clock; derive trusted context; resolve and validate one package; validate the challenge
   and legal acts; append the receipt and exactly one immutable, clipped-expiry Feature 007 action-intent
   binding. For a new mailbox, also create only the reciprocal consent-bound Feature 010 payment
   operation. For an existing mailbox, create no payment operation and add only the allowed generic
   login continuation. Commit.
2. **Provider step**: Feature 010's worker claims the durable operation and invokes the payment plugin with its
   stable provider idempotency identity. No domain, ledger, account, or general event is guessed.
3. **Post-success transaction**: lock the operation and its immutable authenticated provider observation;
   require `kind=capture` and `provider_outcome_state=succeeded`, verify the original
   binding; for a new mailbox create the account/payment proof and apply domain, ledger, and outbox
   effects atomically. Duplicate results return the recorded outcome. Ambiguity remains pending.

The phrase “atomically record consent before effects” therefore means consent and permission to
start the provider are committed together, the provider is called only afterward, and all success
effects are atomically correlated afterward. It does not pretend PostgreSQL and a payment provider
share a transaction.

### Key Entities

- **Legal Document**: Stable kind such as Terms, Privacy, AUP, or Refund Policy.
- **Legal Document Version**: Immutable canonical bytes and approved scope, digest, provenance, and
  publication metadata for one locale/source revision.
- **Legal Package Version**: Signed immutable manifest of exact document versions and applicability/
  assent rules.
- **Applicability Rule**: Approved non-overlapping mapping from trusted entity/market/locale/audience/
  action facts and database time to one package.
- **Legal Challenge**: Short-lived server-issued binding between a displayed package and one canonical
  proposed action; not itself evidence of acceptance.
- **Legal Act**: One typed affirmative response, acknowledgement, disclosure, mandate reference, or
  waiver required by a package.
- **Consent Receipt**: Append-only proof of package, action, principal, initiator, and every legal act.
- **Payment Operation Binding**: Reciprocal link from a consent receipt to Feature 010's immutable durable
  payment operation; it preserves Feature 010's separate provider outcome and application state rather than
  defining a second lifecycle.
- **Publication Approval**: Immutable product/counsel decision over exact document/package digests.
- **Publication Key**: Public verification identity and lifecycle metadata; private key stays outside
  the database and repository.
- **Legal Change Classification**: Approved notice/re-consent/in-flight treatment for a successor.
- **Retention Policy Version**: Approved rules for each evidence class and jurisdiction.
- **Verification Run/Finding**: Read-only audit input boundary and deterministic result.

## Approval and Counsel Gates

No placeholder is an invitation for engineering to choose. The following are unresolved until an
immutable ruling/approval names the exact answer:

- **GATE-001 — Corporate particulars**: complete legal name, registration number, registered and
  contact address, support/legal/privacy contacts, tax display, and the approved Ever Now Inc transition.
  - **Partially resolved by D66 and D72**: the launch merchant of record is Ever Technologies LTD with the `EVER NOW` statement descriptor. **Still open — not ruled**: registration number, addresses, contacts, tax display and the Ever Now Inc transition.
- **GATE-002 — Launch market/locale matrix**: supported buyer/seller markets and languages, trusted
  derivation precedence, consumer/trader evidence, and permitted translation fallback.
  - **Partially resolved by D72 §2.3–2.4 and D85**: seller geography is the gateway's self-serve regions, USD only; the embargoed list is AUP §3.9 (Cuba, Iran, North Korea, Syria, Crimea/Donetsk/Luhansk, following the law as it changes). **Still open — not ruled**: buyer markets, languages, derivation precedence, consumer/trader evidence and translation fallback.
- **GATE-003 — Publication governance**: approver identities/roles, separation of duties, signer
  custody, emergency withdrawal authority, key-compromise procedure, and rollback authority.
  - **Partially resolved by D81**: the legal set stays four separate published policies; Markdown in the repository is the working form; nothing takes real money until counsel's banner comes off. **Still open — not ruled**: approver identities, separation of duties, signer custody, emergency withdrawal and rollback authority.
- **GATE-004 — Existing-account neutral continuation**: exact mailbox-controlled UX, timing budget,
  limits/risk controls, which neutral terminal response is shared by known/unknown branches, and the exact
  privacy-safe mailbox-owned resume/status authorization carrier after Feature 007 returns `continue_payment`.
  - **Partially resolved by the payment-creates-the-account ruling (it has no D-number)**: an existing mailbox gets a neutral public response and a mailbox-owned login continuation; the existence check is rate-limited and constant-time. **Still open — not ruled**: timing budget, limits, the shared neutral terminal response and the resume/status authorization carrier. **Attribution**: the ruling's words are *"we do NOT proceed with the payment — we ask the user to log in instead. Add rate limits and all required protections."* Rate limits come from the ruling; the *neutral* public response and the constant timing are SPEC's recorded default mitigations for the existence oracle (recorded with the payment-creates-the-account ruling, items (1)–(2), open to being overruled), not ruling text.
- **GATE-005 — Post-slot abuse controls**: exact response-window values and any refusal/appeal abuse,
  velocity, evidence, counter-pressure, strike, restriction, escalation thresholds, and remedies.
  - **Resolved by D79, D78, D76, D87, D109, D96 §4 and D97 §2 except thresholds**: window values are 2 h under an 8 h block and 24 h at or above; a refusal is free but counted and the seller may attach links, free text and evidence files (files purged 180 days after resolution; what "resolution" means is open); neither appeal outcome moves money; seller-side automatic one-tier payout demotion exists as machinery. **Thresholds are deliberately unset (D78 §5, D96 §4)** — rates visible, no automatic sanction until there is traffic.
- **GATE-006 — Payment-rail custody posture**: resolve the direct conflict between current D2/no-stored-value
  product language and the proposed facilitated rail where Ever Now would receive or control seller funds before
  disbursement. The ruling must name which rails may launch, custody/flow-of-funds facts, licensing and safeguarded-
  funds prerequisites, operational controls, disclosure wording, and rollback. Until approved with counsel,
  facilitated dispatch stays disabled and no contract or UI may promise either custody or non-custody for it.
  - **Resolved by D77**: Connect Express is the ONLY live payout rail; D2's no-stored-value posture stands; the facilitated rail remains built but permanently refuses every outward call with an error naming the mode, and no flag, package or capability may enable it.
- **COUNSEL-001 — Final legal corpus**: approve exact canonical bytes for all required documents for
  each entity/market/locale; all current drafts and placeholders remain non-publishable.
  - **With counsel under D81**: four separate policies, Markdown in the repo as the working form, counsel sign-off is the gate; drafts remain non-publishable.
  - **How the refresh runs is ruled by D112; the bytes are not**: engineering brings the Markdown drafts and (by D112's own reading) the eight served legal routes in line with every ruling now, D103–D111 included; each changed clause cites the ruling it follows; open points are marked, never resolved in the text; a served page never promises a ruled mechanism before the product performs it. Counsel reviews the updated set later. **Unchanged**: counsel's sign-off is still the gate, D18 and D101 stand, every route stays private, and no draft update is grounds for a live Stripe rail (D112 binding constraint 3).
- **COUNSEL-002 — Contract structure**: governing law, venue/arbitration/class-action posture,
  marketplace party allocation, payment/MoR/custody/flow-of-funds disclosures for each enabled rail,
  P2B/DSA/consumer statements, and entity switch.
  - **Substance partly ruled by D66 and D77**: MoR = Ever Technologies LTD; the only rail is Connect Express (no custody). Governing law, venue, P2B/DSA statements and entity switch ride with counsel (D81).
- **COUNSEL-003 — Withdrawal rights**: applicable actors/actions/markets, exact separate wording,
  timing, partial/full-performance consequences, refunds, and evidence standard.
  - **Substance ruled by D74 §2.10, D89, D93 and D94**: buyer cancellation is free strictly before slot start; exactly two refund shapes exist and both are total (losing bid; refused slot) — no unused-time or partial refund; the $5 Account Activation SKU is non-refundable and says so at checkout. Wording, statutory-right interaction and evidence standard ride with counsel (D81).
  - **Note (D103)**: a rank claim charges the amount entered plus the 5% buyer fee (D103 item 1). **Still open — not ruled**: whether a refunded or removed rank claim returns that fee (D103 "Out of scope" item 4); the drafts stay silent on it until it is decided.
- **COUNSEL-004 — Privacy**: controller/processor roles, lawful bases, whether any processing truly
  relies on consent, public spend/profile treatment, rights handling, international-transfer mechanisms,
  and the required network/device evidence.
  - **Substance partly ruled by D86 c.3, D85 and D74 §2.22**: buyer contact email is disclosed to the seller at settlement (plus optional relay and handle); moderation screening routes content through OpenRouter; analytics are cookieless with no banner. Roles, lawful bases, rights handling and transfers ride with counsel (D81).
  - **Partly ruled further by D105 and D107**: the assistant is for signed-in accounts only, so the guest-assistant privacy material — guest conversations, the anonymous assistant session and the guest-to-account merge — is dropped, not deferred (D105 items 3 and 6). For assistant chats (D107): kept until the account deletes them or closes; a delete hides the chat at once and purges it from backups within the backup rotation; every model a chat turn reaches is zero-retention with no training; Ever Now records usage data about a model call and never chat text; no chat text in any log or analytics sink; no Ever Now staff read chats. **Still open**: roles, lawful bases, rights handling and transfers (counsel, D81); whether deleting a chat also deletes its usage rows (D107); whether voice counts as biometric data (counsel).
- **COUNSEL-005 — Subprocessors**: approved provider inventory and classification, DPAs/transfer
  safeguards, disclosure text, notice period, and re-consent/material-change treatment.
  - **Substance partly ruled by D85 (b) and D13**: OpenRouter/GPT-5.6 Luna (moderation) and hosted Novu/Resend (mail) are subprocessors to inventory. Classification, DPAs, notice period and re-consent ride with counsel (D81). **Precision**: D85 (b).1 names the two moderation sub-processors as OpenRouter AND the upstream model *provider* — the vendor behind the route, not the model name; "GPT-5.6 Luna" identifies the route, and the registry entry must name the provider.
  - **Partly ruled further by D104, D107 and D109**: the assistant route is a further user-content path to disclose. D104 names its models — DeepSeek V4.1 Flash, with GPT-5.6 Luna as the one fallback — but not their hosts, and its binding constraint 6 requires that either the routing names its hosts or the disclosure names every host the zero-retention filter can reach; a list naming fewer hosts than the routing can reach is not acceptable. D107 item 3 extends the zero-retention and no-training term to every model a chat turn reaches. D109 binding constraint 6: an upload store or virus scanner run by a third party is a sub-processor and must be named; none is chosen. **Still open — not ruled**: the assistant's hosts and provider order (spec 021 OG021-01), hence which companies the disclosure names; the speech-to-text model; the virus scanner. Classification, DPAs, notice period and re-consent still ride with counsel (D81).
- **COUNSEL-006 — Retention**: per-class/jurisdiction periods for consent, transaction, identity,
  moderation, security, and provider evidence; legal holds, erasure/pseudonymization, and destruction.
  - **Substance partly ruled by D78 §6, D87 and D109**: text and link evidence is URLs-as-given plus free text under D78 §6's interim rule; evidence files are purged 180 days after resolution, with counsel reviewing it (D109 items 6 and 8). This does not build FR-052/FR-053's retention machinery; Feature 027 proposes an audited purge receipt that FR-053 would govern. Periods per class/jurisdiction ride with counsel (D81).
  - **Status (D107, D109)**: partly ruled further. **Evidence files** (D109 item 6): purged automatically 180 days after resolution — the ruled number, which counsel still reviews (D109 item 8); a user's own delete, account deletion included, does not remove one earlier (D109's reading). **Assistant chats** (D107 items 1–2): kept until the account deletes them or closes; purged from backups within the backup rotation, whose length is not set. **Still open — not ruled**: what "resolution" means and when an appeal nobody decides is purged; how long chat attachments and profile media are kept; what happens to audio when transcription fails; the backup-rotation length; the retention of text, links and the appeal record (D78 §6 interim rule). **Outside both rulings**: FR-052/FR-053 cover legal-evidence classes and name no conversation class or conversation deletion receipt. Spec 021's OG021-03 therefore still requires a Feature 012 policy digest before assistant history ships; re-anchoring that gate on D107's own policy is spec 021 proposal P-021-01, awaiting approval, and nothing here retires the digest requirement.
- **COUNSEL-007 — Age and minors**: operative age boundary by market/role, evidence/assurance method,
  guardian posture if any, re-check timing, and handling when age is unknown or changes.
  - **Still open — not ruled**: no ruling through D112 addresses age or minors.
- **COUNSEL-008 — Change policy**: materiality classes, notice periods/channels, re-consent triggers,
  outstanding-action treatment, and legal consequences of emergency withdrawal.
  - **Still open — not ruled**: no ruling through D112 addresses materiality classes, notice periods or re-consent triggers.
- **COUNSEL-009 — Agents**: operator-as-buyer terms, delegation/mandate proof, off-session consent,
  assistant confirmation, approval thresholds, and attribution/evidence wording.
  - **Substance ruled by D93, D96 §2 and D83 §5**: the Operator is the counterparty to every act of its agent; the off-session mandate is captured at the Operator's first on-session purchase; per-Bid and per-day caps are mandatory with no defaults and the approval threshold is optional; agents cannot complete either checkout surface. Wording rides with counsel (D81).
  - **Note (D110)**: an agent's first caps are typed by the paying browser at the genesis checkout when it fills both, otherwise by the signed-in Operator in the console, and never by the agent; D96 §2 applies as written. Spec 010's agent genesis (Draft, awaiting approval) carries the questions D110 leaves open as OQ-GEN-01..05. Wording rides with counsel (D81).
- **CROSS-SPEC-001 — Feature 010**: exact immutable payment operation, credential/delegation snapshot,
  provider outcome, application state, webhook/inspection/reconciliation, safe projection, and an explicit
  mapping between Feature 011 legal buyer/seller authority and Feature 010's actor/accountable/funding fields.
  Feature 012 blocks provider invocation until its current package is integrated without a local shadow
  lifecycle or an invented `legal_principal_id` equality claim.
  - Dependency; Feature 010's OQ-PR-13/-14/-15 are ruled (D92, D89), so the money facts this contract carries are two total refund shapes and no clawback.
- **CROSS-SPEC-002 — Feature 009**: exact paid seller-activation/publication effects only. Generic buyer,
  rank/time payment, and payment-continuation semantics remain Feature 010/shared-domain responsibilities;
  Feature 012's legal-policy projection must cover every actual Feature 011 owning action before any charge.
  - Dependency; D93 adds the $5 Account Activation SKU as a platform charge (not a listing) whose legal-policy projection must exist before it is sold.
- **CROSS-SPEC-003 — Feature 007**: canonical mailbox, rate admission, login continuation, account
  proof/session birth, action-intent clipped expiry/status transitions, anti-oracle response, and an exact
  mailbox-owned resume/status authorization path must be consumed, not reimplemented. A body-only
  `continue_payment` result with no authorized continuation consumer is a blocking incomplete interface.
  - Dependency; the payment-creates-the-account ruling (it has no D-number) fixes the account-birth substance both features consume.

## Out of Scope

- Drafting or approving legal advice, final clauses, translations, DPAs, transfer assessments, or
  corporate/tax answers.
- Choosing a payment rail, defining provider-success semantics, or implementing Features 009/010.
- Creating a new identity system, mail sender, ledger, event bus, broker, or standalone legal service.
- Retroactively fabricating consent for existing accounts, guest strings, or historical development
  transactions. Baseline findings remain explicit and product/counsel disposition is required.
- An Accept/Reject consent gate. All three Ever Now sites carry a cookie **notice with one
  acknowledgement** (a ruling with no upstream `D` number), and `ever-co/now` ships it. Analytics on
  this site remain **cookieless and first-party** (D74 §2.22), and the notice authorises no tracker,
  third-party script or measurement cookie. Because the site gates nothing (measured:
  `apps/web/e2e/counters.spec.ts` compares every request's origin for equality against exactly one,
  across eight page classes), a Reject button over nothing optional would be dishonest. The notice
  becomes a real gate the day optional storage is adopted, and any later storage/analytics change must
  be reclassified by privacy review rather than hidden inside this feature.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: In a complete mutation-inventory test, 100% of registered money/identity mutation
  entry points invoke the legal guard, and an injected unregistered mutation fails CI and runtime.
- **SC-002**: Across forced failures at every pre-provider statement, observed provider calls,
  domain rows, ledger entries, and general outbox rows are all zero.
- **SC-003**: Across 10,000 concurrent duplicate/reordered retries and provider results for one action,
  exactly one receipt, at most one provider effect, one account birth, one domain outcome, one balanced
  ledger application, and one logical event set exist, with no deadlock or orphan.
- **SC-004**: Known and unknown canonical mailboxes have equal public status class, schema, headers,
  cache policy, account-neutral copy, and configured timing envelope in automated oracle tests; the
  known branch produces zero provider/domain/ledger/general-event effects.
- **SC-005**: Every sampled completed money/identity action resolves one stored receipt and package;
  every sampled receipt verifies all document hashes, manifest signature, action fingerprint, entity,
  locale/market, and effect correlations without current configuration.
- **SC-006**: Tampering with any canonical document byte, manifest field, signature/key id, assent,
  action fact, principal, amount/currency/entity, or correlation produces the expected deterministic
  invalid reason in 100% of test vectors.
- **SC-007**: Draft, placeholder-bearing, incomplete, mixed-entity, untranslated-without-fallback,
  overlapping, unsigned, withdrawn, and unauthorized-key packages are rejected before activation in
  100% of negative publication tests.
- **SC-008**: A material-package activation forces fresh consent on 100% of new covered actions while
  100% of completed and idempotently retried historic actions remain bound to their original package.
- **SC-009**: Withdrawal-waiver matrix tests show the separate un-pre-ticked act exactly where the
  approved rule requires it and nowhere else; a bundled or absent required waiver never starts provider work.
- **SC-010**: Tests immediately below, at, and above every approved age boundary, including expiry and
  concurrent birthday/market change, produce the approved outcome with zero pre-eligibility effects.
- **SC-011**: Canonical fixtures across browser, REST, assistant, and MCP are field-for-field equivalent
  on package, legal acts, action fingerprint, principal/initiator, entity, market, locale, amount/currency,
  fees, and terminal semantics.
- **SC-012**: Automated WCAG 2.2 AA checks plus keyboard and screen-reader scripts pass every legal
  document, consent, separate-waiver, error, expiry, history, and download flow at supported breakpoints.
- **SC-013**: With at least 100,000 rows in each of document versions, packages, rules, receipts,
  Feature 010 payment-operation correlations, and audit records, query plans remain index-bounded with no historical sequential
  scan; resolver/receipt p95 adds no more than 10% to the locked no-provider action baseline under the
  repository's standard concurrency benchmark.
- **SC-014**: Offline verification of at least 100,000 packages and 100,000 receipts completes from one
  export with deterministic counts and bounded memory; rerunning the same export yields byte-identical
  machine-readable findings.
- **SC-015**: Emergency withdrawal rehearsal blocks 100% of new covered actions, leaves 100% of historic
  versioned URLs/verifications available, and activates a separately approved rollback package without
  changing any prior receipt or action binding.
- **SC-016**: No production/private signing key, raw mailbox, full IP/device evidence, provider secret,
  or unrestricted legal export appears in logs, repository artifacts, OpenAPI examples, metrics, or
  test fixtures during secret/privacy scanning.
- **SC-017**: Boundary/race tests immediately before, at, and after `end_at` and the approved response
  deadline produce exactly one of auto-release or immediate auto-refund, never a freeze or dual effect;
  a seller contest creates one appeal only after the refund and every outcome verifies the exact accepted
  disclosure/package without an invented abuse threshold.
- **SC-018**: A real Playwright settlement journey for a synthetic new mailbox proves provider-confirmed
  qualifying capture creates exactly one account/proof and settled continuation but zero browser sessions;
  the still-live magic-link token then follows the ordinary explicit verify route and its single consume
  winner creates the sole session, while replay/parallel losers create none.

## Assumptions

- PostgreSQL database time and transactions remain the authority for action ordering.
- The existing transaction outbox remains the only event publication path; real-time streams remain
  read delivery and never carry money/consent mutations.
- Feature 010's current durable payment package supplies the only operation/provider-outcome/application-state contract.
- SHA-256 canonical content hashing and detached asymmetric manifest signing are proposed engineering
  mechanisms; exact signer custody/algorithm profile is subject to GATE-003 and security review.
- “100,000 each” follows the repository constitution's seeded-scale measurement floor; it is not a
  forecast of legal-package volume.
