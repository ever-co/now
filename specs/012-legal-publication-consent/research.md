# Research: Legal Publication and Transaction-Bound Consent

**Method**: Read-only repository and local product-corpus inspection. This document does not supply
legal advice and does not promote research proposals into product/counsel rulings.

## Sources Inspected

The investigation covered:

- the roadmap, especially the legal-set launch gate, Feature 012, four-surface parity, and OpenAPI
  requirements.
- the decision log and D02, D03, D04, D06, D10, D12–D14, D17, D25, D30–D33, D35, D38–D41,
  D45, D57, D58, D61, D62, D66, D72, and D74.
- All product research files by inventory, headings, and legal/payment/identity/market/
  locale/agent keyword sweep, with deep reads of the payment, user-flow, page/IA, MCP/agent,
  legal-risk, synthesis, payment-rail, agent-commerce, and agent-readable-page sections.
- The complete draft legal inventory and publication README under `product/legal/`, including the
  Terms, Privacy, AUP, Refund/Cancellation, and Stripe application pack attention lists.
- Derived product docs and architecture docs for money, payment rails, agents, trust/safety,
  routes, testing, and transaction/outbox behavior.
- Current web `/tos` and `/privacy` routes; API router and all current mutation handlers; auth,
  account/session/mail behavior; ledger, idempotency, outbox, and platform-entity migrations; money
  and plugin contracts; and existing OpenAPI generation/dependency layout.
- Features 002 and 007. No contract is inferred from a package that is absent.
- the payment-creates-the-account ruling and the post-slot auto-release ruling (neither has a D-number).

## Findings by Authority

### Confirmed repository facts

| Finding | Evidence/consequence |
|---|---|
| The four legal documents are drafts, not publication artifacts. | Each is marked `NOT published`; placeholders and counsel-attention lists remain. No real charge may use them. |
| Current public legal routes are summaries, not the corpus. | `/tos` and `/privacy` hard-code draft `#v1`, entity prose, and `noindex`; they have no signed manifest or immutable version retrieval. |
| No durable consent model exists. | No document/package/applicability/receipt tables or receipt foreign keys were found in account, ledger, claim, bid, slot, or outbox schemas. |
| Money history already stores entity. | D66's `platform_entity` is required on ledger entries and covered by their integrity model; legal evidence must preserve the same dimension. |
| Current mutations combine domain/ledger/outbox in PostgreSQL. | Claim and bid application can be atomic locally, but there is no provider network call or legal guard. |
| Current magic-link verification creates unknown accounts. | The reviewed current code does this; Feature 007's newer spec explicitly replaces it with payment-qualified account birth. |
| Current unauthenticated money bodies accept caller identity strings. | This is transitional and cannot be used as legal principal proof. The payment-creates-the-account ruling replaces future signed-out effects with mailbox-bound continuation. |
| Current claim/bid requests already carry locale/market-like fields. | They are caller input today and cannot be treated as authoritative legal applicability facts. |
| Existing idempotency is mutation-specific. | Feature 012 needs one action identity that keeps package/receipt and Feature 010's immutable payment operation/final effects together. |
| The outbox is same-transaction and the stream is not a mutation path. | Legal ordering must preserve that invariant; a stream event cannot repair missing consent. |

### Binding product rulings already available

| Ruling | Feature 012 consequence |
|---|---|
| D66 | Launch MoR is Ever Technologies LTD; entity is runtime scope stored on history; Terms/receipts/invoices use the entity in force at the time; target transition to Ever Co. LTD remains planned. |
| D72 | Amount and currency travel together; provider geography is constrained; legal applicability cannot ignore currency/market/provider availability. |
| D74 | Legal docs gate first payment; withdrawal handling is separate where applicable; legal UX targets WCAG 2.2 AA; cookieless analytics means disclosure without a banner. |
| D33 | Terms must not acquire a non-circumvention/walled-garden clause; agent/API legal surfaces cannot hide seller links or transaction options. |
| D35/D50 | Quality disclosure appears at the decision point on human and machine purchase surfaces but is read, not converted into a checkbox. |
| D4 | The operator is legal buyer for an agent; delegated payment requires mandate/caps/approval evidence. |
| Payment creates the account | Any person may initiate signed-out money action; collect e-mail at payment; known account means no charge and neutral mailbox-controlled login; successful charge precedes new account birth. |
| Post-slot auto-release | `end_at` is the post-slot eligibility boundary; silence past the window auto-releases; timely buyer refusal immediately auto-refunds without staff; seller contest is a staff appeal. Abuse/counter-pressure thresholds remain unruled. |
| Stored-value conflict | Current D2 and wallet/API/UI language says Ever Now holds no stored value, while the proposed facilitated rail would place undisbursed seller funds under Ever Now control. This is a legal/product conflict, not an implementation detail; GATE-006 and COUNSEL-002 must resolve it before facilitated dispatch or copy is enabled. Connect Express and facilitated modes remain separately classified. |
| Feature 007 boundary | Auth owns canonical mailbox/login/session; successful-payment-only birth is ruled; Feature 010 owns the operation/provider outcome, Feature 009 owns seller activation only, and Feature 012 owns legal consent. |

### Counsel/rulings not available

The draft corpus itself flags the unresolved corporate particulars, governing law/forum, consumer
withdrawal language and mechanics, privacy lawful bases, public-spend treatment, transfer mechanisms,
subprocessor details, retention periods, age assurance, dispute/clawback terms, and material-change
notice. Research is not a substitute for a ruling. The complete gate list is in `spec.md`.

## Decision 1 — One Server-Side Applicability Resolver

**Proposed implementation**: A core legal guard resolves one immutable package from trusted facts and
is called by the one action layer. Browser, REST, assistant, MCP, workers, webhooks, and CLI adapters
may format the result but cannot choose it.

**Why**:

- Entity, market, locale, action, principal, age, and time jointly decide what applies.
- Client-selected `market`, `locale`, or document version is evidence of preference at most, not legal
  authority.
- Multiple independent resolvers would drift and violate the one-action-layer constitution.

**Rejected alternatives**:

- **Checkbox stores `tos_v1`**: loses Privacy/AUP/Refund versions, entity, locale, waiver, action, and
  exact bytes; `v1` can be silently republished.
- **Use current Terms when reading history**: turns configuration change into evidence mutation.
- **Each plugin chooses legal docs**: a plugin could waive a core admission gate and surfaces diverge.
- **Geo-IP alone determines market**: VPNs, travel, billing country, residence, seller country, and
  entity rules can conflict; precedence requires counsel approval.

## Decision 2 — Signed Manifest Over Immutable Canonical Documents

**Proposed implementation**:

- Store immutable canonical document bytes in durable object/file storage through the existing
  storage boundary, with metadata in PostgreSQL.
- Hash canonical bytes with SHA-256.
- Canonically serialize the package manifest and sign it with a detached asymmetric signature.
- Store only public key/lifecycle metadata in PostgreSQL; keep private signing material in the
  deployment's approved secret/HSM boundary.
- Publish a package only after exact-digest product/counsel approvals and completeness checks.

**Why signing is separate from hashing**: A hash proves byte identity only if the expected hash is
trusted. A signature binds the manifest to an authorized publisher and key history. A package manifest
prevents a valid Terms file being paired later with the wrong Privacy version or entity.

**Canonicalization proposal**:

- Documents: UTF-8 canonical bytes, no BOM, LF line endings, exact media type/charset, no runtime
  templating. Renderers consume the same stored bytes/structured source.
- Manifest: RFC 8785 JSON Canonicalization Scheme or an equivalently specified length-framed canonical
  encoding; the implementation and contract test vectors must pick exactly one before code.
- Digest: lowercase 64-character SHA-256 hex.
- Signature: detached Ed25519 is the leading proposal because verification artifacts are compact and
  deterministic. GATE-003/security review must ratify algorithm, key custody, rotation, and compromise
  handling before implementation.

**Rejected alternatives**:

- **Sign rendered HTML**: headers, minification, and renderer changes alter bytes without changing
  controlling prose.
- **Database row hash only**: no publisher authentication and no portable offline proof.
- **Mutable “published” rows**: destroys historical verifiability and makes rollback indistinguishable
  from editing the past.
- **Unsigned emergency publish**: converts an outage into an unapproved legal release.

## Decision 3 — Package Challenge Binds Display to Action

**Proposed implementation**: Resolution returns a short-lived, server-issued challenge containing or
authenticating the package id/digest, canonical action fingerprint, idempotency identity, required
legal-act schema, issue time, and expiry. The acceptance submission returns only typed act responses
plus the challenge. The server recomputes all trusted facts after acquiring locks.

The canonical action fingerprint must length-frame and purpose-separate at least:

- mutation class and stable target identifiers;
- actor/legal principal and initiator kind where known;
- amount, currency, fees, action semantics, and platform entity for money;
- canonical-mailbox keyed fingerprint for signed-out initiation;
- market/locale facts selected by the approved resolver;
- client idempotency identity and schema version.

The challenge is not the receipt. A receipt exists only after the acceptance transaction commits.

**Rejected alternatives**:

- **Trust hidden inputs**: browser/API clients can change them.
- **Consent cookie**: not transaction-bound, does not cover API/MCP, and can outlive package changes.
- **Accept first, calculate price later**: the actor did not accept the action they were charged for.
- **Long-lived reusable consent token**: replay across sellers/actions/entities becomes possible.

## Decision 4 — Two Transactions Around Provider I/O

The provider cannot participate in PostgreSQL atomicity. The safe ordering is:

```text
resolve + receipt + Feature 007 action-intent binding + Feature 010 payment operation binding COMMIT
                      ↓
             provider call (idempotent)
                      ↓
qualifying capture outcome + account/domain/ledger/outbox + application_state=applied COMMIT
```

The first transaction is the proof that provider invocation is allowed. The second transaction is the
only place a qualifying Feature 010 provider outcome becomes account/domain/ledger/general-event effects. No open DB
transaction spans provider I/O.

For an existing canonical mailbox, the first transaction branches before payment-operation creation:

```text
resolve + receipt + unexecuted Feature 007 action-intent binding + generic login continuation COMMIT
provider/domain/ledger/general event = zero
public response = neutral; mailbox controls disclosure
```

This is a narrow exception to “no outbox before provider”: the ruling explicitly permits the
generic login continuation and forbids every other provider/domain/ledger effect. Login mail remains
in the existing transactional outbox; it is not a direct provider call inside the request transaction.

**Failure analysis**:

| Failure point | Required state |
|---|---|
| Challenge/assent invalid | No receipt, payment operation, provider call, domain, ledger, or outbox. |
| Receipt insert succeeds but transaction rolls back | Nothing visible; worker has no payment operation to claim. |
| Receipt/operation commit, worker unavailable | Pending, safe to resume; no provider call yet. |
| Provider declines | Durable decline correlated to receipt; no account/success domain/ledger/outbox. |
| Provider times out after possible success | Ambiguous/pending; no guessed account or ledger; reconcile using same provider idempotency identity. |
| Provider success, final transaction fails | Success fact retained; retry finalization without charging again or rebinding package. |
| Duplicate/reordered webhook | Lock and unique finalization identity return recorded outcome. |

**Rejected alternatives**:

- **Provider first, consent later**: explicitly violates the feature objective.
- **Provider call inside DB transaction**: holds locks across unbounded network I/O and still cannot
  roll the provider back.
- **Write ledger before provider**: ledger would claim money that may not exist.
- **Create account before provider**: contradicts the payment-creates-the-account ruling.
- **Use one generic retry queue**: ambiguous payment, mail, domain, ledger, and account effects have
  different idempotency and recovery semantics.

## Decision 5 — Legal Evidence Is Typed, Not “Everything Is Consent”

The draft Privacy Policy lists several lawful bases. Treating Privacy disclosure as consent would be
legally and technically inaccurate. The receipt therefore contains typed legal acts:

- Terms acceptance;
- policy acknowledgement/incorporation;
- explicit optional consent where counsel actually selects consent as the basis;
- separate withdrawal consent/acknowledgement where applicable;
- disclosure-seen evidence for D35 and paid-ranking copy, without manufacturing a checkbox;
- operator mandate/approval reference for agents.

The package declares which acts are required. Counsel approves the taxonomy and copy. The receipt
records the actual response, not a synthesized `accepted=true`.

## Decision 6 — Locale, Market, Entity, and Document Applicability

Applicability is a data model, not route branching. Proposed matching dimensions are:

1. database effective time;
2. platform entity;
3. action class;
4. buyer/seller/principal jurisdiction facts approved for that class;
5. audience/consumer-trader/operator status supported by verified evidence;
6. requested and approved display locale;
7. package effective interval and priority only where explicit non-overlap rules permit it.

There must be exactly one result. A locale fallback is not assumed. The current English drafts say
English controls only where law permits, which itself needs market-specific approval. Translation is a
separate immutable version bound to its exact source, not a mutable text layer over the English hash.

## Decision 7 — Re-consent Is an Approved Change Classification

Semantic version numbers do not decide materiality. Every successor package must be accompanied by an
approved classification:

- no new act; new actions only;
- notice required, with channel/period;
- fresh acceptance required at next covered mutation;
- outstanding challenges invalid;
- in-flight intents blocked/cancelled under explicit legal/rail rules.

Completed and idempotently replayed actions stay on their original package. This preserves evidence and
prevents retroactive contracting. Emergency withdrawal stops new resolution but never deletes history.

## Decision 8 — Age Eligibility Fails Closed, Mechanism Remains a Gate

The draft corpus says 18+ (or higher age of majority) but also admits current KYC occurs only before
payout and card possession is not an age check. The engineering rule can be fixed without inventing
the legal answer: any covered action requiring age eligibility must have approved, current evidence or
stop before provider/identity effects. COUNSEL-007 decides boundary, evidence, roles, markets, and
re-check timing. No implementation may quietly promote card possession, a checkbox, or seller payout
KYC into buyer/seller age proof.

## Decision 9 — Privacy, Subprocessors, and Retention

The legal corpus currently names provider categories and several vendors, but transfer regions,
DPAs/TIAs, roles, and actual deployment use remain incomplete. Publication must source disclosures from
an approved registry and distinguish:

- always used by the deployment;
- optional/configured;
- hosted-only;
- self-host-only;
- available but not active.

For broad accurate coverage, optional vendors are described as providers that “may be engaged.” The
system must not claim every built adapter receives data. A vendor/transfer change carries an explicit
notice/re-consent classification.

Retention periods in the draft (for example life plus six years or transaction seven years) remain
proposals pending counsel. The model therefore versions policy without hard-coding a number. Legal hold,
access, archival, pseudonymization, erasure interaction, and destruction proof are first-class. Money
and required legal evidence never disappear through an application cascade.

## Decision 10 — Historic Verification and Rollback

Verification must work from an export containing canonical public artifacts, signatures/public keys,
receipts, and privacy-minimized action correlations. It recomputes rather than trusts `valid=true`.
Reason codes distinguish missing artifact, hash mismatch, bad signature, unknown/revoked key, no/ambiguous
applicability, action mismatch, missing act, cross-entity reference, and effect ordering violation.

Rollback is prospective activation of another approved package, not a database rollback over evidence.
A withdrawn package remains retrievable. A compromised key remains in key history with effective
revocation/compromise metadata so an auditor can distinguish “signed before compromise” from “unknown key”
according to the approved security policy.

## Decision 11 — Four Surfaces, Accessibility, and Performance

- One Rust action-layer type is serialized to REST, browser server functions, assistant, and MCP.
- Legal reads are public and independent of SSE, authentication, and payment/provider health.
- Browser controls use native form semantics, explicit labels, separate checkboxes, focus/error
  management, keyboard operation, zoom/reflow, language metadata, and no-JS submission.
- API/MCP return package metadata, exact acts, versioned links/digests, and structured stale/required
  results. An assistant cannot convert generated prose or a tool call into consent.
- Resolver indexes target the applicability dimensions and effective interval; receipt indexes target
  action/idempotency, principal, package, and time. Current resolution never scans historic receipts.
- The repository constitution requires meaningful seeded measurement at 100,000+ qualifying entities.
  The plan therefore benchmarks at least 100,000 rows in every core legal table and uses query-plan
  assertions plus relative action-latency budget rather than an unmeasured absolute promise.

## Decision 12 — Post-Slot Refusal Is an Automatic Refund, Not a Frozen Dispute

**Decision**: The immutable purchased slot `end_at` begins eligibility for the approved post-slot
response window. Silence past that window auto-releases to the seller. A buyer refusal inside the window
immediately auto-refunds without staff. A seller contest comes after/against that refund and opens a staff
appeal; it does not freeze the buyer's refund.

**Feature 012 consequence**: Before purchase, the exact applicable package must disclose and the receipt
must bind the `end_at`, response-window policy/version, silence consequence, refusal/refund consequence,
seller appeal path, controlling Terms/Refund versions, and approved amount/fee treatment. The fulfillment
action must use the purchase's stored policy/package, not current copy/settings. Boundary and race decisions
use post-lock database time, and release/refund are mutually exclusive idempotent terminal money effects.

**Still gated**: exact window values, abuse/counter-pressure thresholds, evidence demands, strike/
restriction/escalation thresholds, and appeal remedies have not been ruled. Engineering may implement a
typed, disabled policy slot and fail closed, but may not select numbers or consequences.

**Rejected alternatives**:

- **Refusal freezes money for staff**: directly contradicts the 09:26 ruling and recreates the current
  stuck-dispute failure.
- **Seller contest delays refund**: turns the appeal into first-instance staff adjudication.
- **Use current refund policy at refusal time**: changes the bargain after purchase and breaks evidence.
- **Infer abuse threshold from traffic**: makes unattended money movement depend on an unapproved rule.

## Proposed Component Placement

No new service or broker is justified.

| Concern | Proposed existing boundary |
|---|---|
| Immutable models, canonicalization, resolver, challenge/receipt validation | New `crates/legal` T2 primitive, beside auth/ledger, with no provider dependency |
| Schema/migrations | `crates/db/migrations/` and legal crate queries |
| Provider-intent worker orchestration | Existing `crates/worker` and payment plugin contract, finalized with Feature 010 |
| REST/OpenAPI and action guard | Existing `crates/api` router/composition root |
| Browser legal routes/forms | Existing `apps/web` routes and one shared typed client |
| Assistant/MCP adapters | Existing assistant plugin/API composition; thin adapters only |
| Canonical document storage | Existing storage contract/provider; DB stores immutable locator and digest |
| Offline verification/publication commands | Existing `ever-now-admin` CLI binary |
| Audit/event delivery | Existing PostgreSQL/outbox/worker paths |

A new primitive crate is proposed because auth, API, worker, CLI, and every money plugin need the same
invariant without upward/sibling dependency violations. It is not a network service. If tier analysis
finds an existing lower crate that can own the primitive without coupling legal policy to money mapping,
the implementation plan may place it there while preserving the single guard.

## Cross-Spec Reconciliation

- **Feature 002**: Legal receipts correlate to money scope and balanced ledger results but do not alter
  accounting mappings or infer provider success from a ledger command.
- **Feature 007**: Reuse canonical mailbox, admission, neutral responses, mail outbox, login/session, and
  payment-qualified account proof. Feature 012 must remove the current early account-birth path only as
  coordinated Feature 007 implementation, not create a second auth system.
- **Feature 009**: Must enumerate exact seller/claim/bid paid-continuation action classes and post-success
  domain effects. Its package was absent; integration is a blocking task.
- **Feature 010**: Its current package defines the immutable payment operation, provider outcome,
  application state, idempotency, reconciliation, and
  webhook facts. Its package was absent; provider execution remains blocked until the contract exists.

## Risks That Remain Deliberately Open

- Final legal text and corporate particulars are not engineering defaults.
- A universal locale/market fallback could be unlawful; no fallback is assumed.
- Provider “successful charge” may differ across authorization/capture lanes; Feature 010 and counsel
  exact qualifying capture observation permitting account/domain effects; Feature 012 imports it.
- Current development data may contain accounts/guest money with no valid consent evidence. The system
  must inventory and classify it; it must not backfill fictional acceptances.
- Legal evidence can become surveillance data if IP/device collection is excessive. Optionality and
  privacy review are requirements, not implementation omissions.
- Cryptographic proof establishes artifact integrity and authorized publication, not legal sufficiency.
