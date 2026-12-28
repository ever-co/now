# Data Model: Feature 018

All names are logical. Implementation keeps plugin-owned tables inside the profiles schema and composes foreign feature facts by contract; cross-plugin foreign keys are not required. No table below is a new service or shadow read model.

## PublicProfileAggregate

| Field | Type | Rule |
|---|---|---|
| `seller_id` | internal seller identity id | Feature 009 authority; never account id and not serialized merely because the aggregate needs it |
| `handle` | canonical ASCII handle | Feature 009-owned, immutable within a profile version |
| `version` | monotonic integer | increments once per committed semantic mutation |
| `semantic_digest` | SHA-256/base64url | canonical public serialization excluding volatile transport metadata |
| `display_name` | optional text, max 60 | seller-authored data |
| `description` | optional text, max 1000 | plain text; sink-specific escaping |
| `locale` | optional BCP-47 tag | display only; locale-market launch is outside this feature |
| `publication_state` | `published` (plus future exact F019 states) | Feature 009 public projection; `under_review` is unavailable until Feature 019 publishes its reciprocal moderation state; listing pause is offer state; D88 `retired` is a terminal route result and never a public snapshot |
| `updated_at` | UTC instant | source-derived `lastmod` candidate |

`seller_kind` and `operated_by` are composed from Feature 009 and are not editable aggregate columns. Listing, price, rank, sales, reviews, legal, and current-slot facts remain owned by their source features.

## ProfileLink

| Field | Type | Rule |
|---|---|---|
| `link_id` | opaque stable public id | changes on destination replacement, survives order/label edit |
| `seller_id` | opaque seller id | ownership scope |
| `type` | registry key | registry version recorded |
| `canonical_url` | absolute normalized URL | raw public destination; never a credential-bearing URL |
| `destination_fingerprint` | SHA-256/base64url | binds proofs and redirects |
| `display_label` | optional text | plain text |
| `display_handle` | optional normalized handle | type-owned rendering, not authority |
| `visibility` | `public`, `hidden_by_seller`, `suppressed` | suppression authority/audit required |
| `position` | small integer | unique per seller; seller-chosen |
| `registry_version` | version string | makes interpretation reproducible |
| `created_at`, `updated_at` | UTC instant | audit/lastmod inputs |

Invariant: public links are unique by `(seller_id, position)` and by approved duplicate semantics. The final cap is GATE-018-001. Database enforcement must match command enforcement.

## LinkVerificationEvidence

| Field | Type | Rule |
|---|---|---|
| `verification_id` | opaque id | immutable evidence identity |
| `link_id` | link id | one destination binding |
| `link_version` | integer | prevents stale proof reuse |
| `destination_fingerprint` | digest | must equal the current canonical destination |
| `method` | ruled method | D58 set: GitHub/Google OAuth, own-domain link-back/well-known/DNS, or signed agent challenge; lifecycle is GATE-018-002 |
| `provider_subject_ref` | encrypted/restricted value or digest | immutable subject where available; never public |
| `verifier_key_id` | key id | registered Feature-018 link-verifier issuer key |
| `proof_version` | version string | strict parser selection |
| `evidence_ref` | immutable restricted reference | retained for historic verification |
| `provider_event_id` | optional id | unique replay/idempotency key |
| `verified_at`, `expires_at` | UTC instant | expiry nullable only when method says so |
| `revoked_at`, `revocation_reason` | optional | append-only revocation evidence |
| `status` | `verified`, `revoked`, `expired` | public badge only for current `verified` |

Public projection includes only state, verified time, verifier key id, and proof version. Provider subject, token, challenge, DNS answer, IP, raw provider event, and evidence URI are restricted.

## LinkVerificationIntent

| Field | Type | Rule |
|---|---|---|
| `intent_id` | opaque id | one-time |
| `seller_id`, `link_id`, `link_version` | binding | must match current authority |
| `destination_fingerprint` | digest | prevents destination swap |
| `method`, `audience`, `registry_version` | versioned | Feature-018 link-verifier handoff |
| `nonce_digest` | digest | raw nonce not retained after completion |
| `created_at`, `expires_at` | UTC instant | exact TTL owner-controlled |
| `state` | `pending`, `consumed`, `expired`, `cancelled` | terminal states do not reopen |
| `idempotency_fingerprint` | digest | conflicting reuse rejected |

## OAuthContinuationBinding

Executable shape: `contracts/oauth-continuation.schema.json`. This restricted one-time record belongs to the Feature-018 link-verifier adapter, not public profile state.

| Field | Type | Rule |
|---|---|---|
| `state_digest`, `nonce_digest` | SHA-256 | raw state/nonce are accepted only at the edge and compared in constant time |
| `intent_id`, `action_run_id` | opaque ids | one already-created verification intent and one existing Feature 011 run; callback creates neither |
| `seller_id`, `link_id`, `link_version`, `destination_fingerprint` | exact binding | re-read after state lock and before applying a result |
| `provider`, `audience` | closed/versioned | GitHub or Google under D58; no caller-selected provider substitution |
| `redirect_origin`, `redirect_path` | fixed canonical values | exact `https://now.ever.co` plus `/v1/link-verification/oauth/{provider}/callback` with the concrete path bound to the same `github` or `google` provider; never a caller/query destination |
| `pkce_method`, `pkce_challenge` | `S256` plus base64url digest | verifier remains restricted/ephemeral and is never serialized publicly |
| `issued_at`, `expires_at`, `consumed_at` | database instants | expired/consumed state cannot reopen |
| `contract_version`, `verifier_key_id` | fixed version/key | unknown version/key fails before provider exchange |

The public callback accepts exactly one of `code` or `error`. It locks and consumes this binding, revalidates the current Feature 007 session/continuation posture required by the exact F011 registration, exchanges only against the fixed provider redirect URI, and resumes only `action_run_id`. Every response is `private, no-store`.

## AvailabilitySchedule

| Field | Type | Rule |
|---|---|---|
| `schedule_id` | opaque id | seller-owned |
| `seller_id` | opaque id | unique current schedule per seller |
| `timezone` | IANA zone | no fixed offset as recurring authority |
| `weekly_ranges` | bounded list | weekday plus `[start_local, end_local)` minute precision |
| `date_overrides` | bounded list | unavailable or replacement ranges, never both |
| `fold_resolution` | explicitly selected `earlier` or `later` | no implicit DST fold and no default while the approval gate is open |
| `lead_time_ns` | non-negative integer string | `<=` Feature 003 purchasable block |
| `version` | monotonic integer | participates in aggregate version |

Range invariants are checked after normalization. Gaps refuse; folds require a declared interpretation. No schedule means no public schedule section, not default availability.

## PublicProfileSnapshot

An immutable-at-version composition whose executable shape is `contracts/public-profile.schema.json`.

Required envelope:

- contract/profile versions, semantic digest, canonical URL, `as_of`, freshness, and provenance;
- Feature 009 identity and publication state;
- optional descriptive identity, links, schedule/availability, listing/offer, ranks, track record, and legal disclosure sections;
- a nullable purchase action that exists only when exact F003/F011/F012 inputs are simultaneously compatible;
- content-addressed share references;
- no private principal, buyer, provider credential, verification subject, IP, or visitor identity.

Snapshot consistency rules:

1. Every source watermark is captured for the read.
2. A section joins only if its owner contract/version is supported.
3. A required owner failure fails the snapshot; an optional owner failure becomes a typed unavailable section.
4. The semantic digest is computed over canonical public facts and source versions, not headers, request id, response freshness, cache age, or the issue/expiry/signature bytes of a transport-specific `/out` URL. Top-level `as_of` is the oldest source instant relied on for the composed truth, while per-section provenance retains each source instant.
5. Renderers cannot enrich it with live queries.

The offer section imports Feature 003's ordered seven-preset ladder. Each rung carries the preset, exact nanosecond duration, eligibility, typed reason when ineligible, and currency-tagged price when eligible. `book_from` is the complete block price for the selected duration: there is no `pricing_mode`, per-minute usage settlement, unused-time remainder, or partial refund. Feature 018 performs no floor arithmetic, seller-kind filtering, slot minting, money rounding, or metering.

The legal section imports Feature 012's exact `package_id`/revision/manifest SHA-256/locale plus all applicable decision-point acts, each with exact act id/kind, action class, copy revision, SHA-256, and published text. It is a read-time disclosure reference, not a consent receipt or an invented document version. Because the reviewed Feature 012 contract predates D89, the purchase action remains null until Feature 012 publishes the exact D89 act; Feature 018 never authors substitute copy.

The track-record section is null at the reviewed dependency generation. Feature 015 states general aggregate invariants but publishes no concrete public schema for a sold-duration/earned/distinct-buyer shape. Once a reciprocal contract exists, Feature 018 may import only its exact privacy-safe settled/non-reversed aggregate with basis, source version, and `as_of`; it never recomputes lifecycle eligibility, payout availability, or buyer cohort. Public feedback additionally waits for GATE-018-007 and Feature 019 display rules.

### PurchaseAction

Executable shape: `contracts/public-profile.schema.json#/$defs/PurchaseAction`.

| Field group | Owner | Rule |
|---|---|---|
| action id/version/manifest digest and URL | F011/F003 | registry-published immutable tuple; no local action metadata |
| slot start/end, commitment version, block duration, block price | F003 | one concrete server-issued offer; values must equal availability/offer facts |
| legal package/revision/manifest and required acts | F012 | exact currently applicable package before the link is exposed |
| `sale_unit=block`, `unused_time_refund=none` | D89 through F012 act | no `pricing_mode`, meter, remainder, consumed duration, or partial refund |

If any required source is missing, stale, incompatible, or degraded, this object is null even when non-actionable offer facts remain displayable. A renderer must never synthesize a purchase URL from handle/slot fields.

## DependencyLock

`contracts/dependency-lock.schema.json` records one exact package/contract digest and compatibility state for each required owner. A dependency is `compatible`, `blocked_missing_contract`, `blocked_incompatible_contract`, or `not_applicable`. Release requires all surfaces enabled by the build to name only `compatible` dependencies; a blocked dependency may remain only when every dependent section/route is demonstrably disabled. Known current blockers are F011 profile action registration, F012 D89 act, F015 public aggregate shape, absent F019, and F024's divergent profile-card contract.

## ActionRun projection

Profile writes have no local success state. The response is the consumer copy of Feature 011's exact `ActionRun` contract in `contracts/feature011-action-run.schema.json`; a committed profile/editor result may appear only as its allowlisted `safe_result`. `received`, continuation, failure, ambiguous, provider, and application dimensions retain F011 meanings. The dependency verifier compares this consumer schema/digest to the source F011 contract and fails mixed generations.

### ImportedTagRankFact

Feature 006 remains authoritative. Feature 018 serializes its versioned fact without reranking: canonical tag id when available, canonical slug, daily versus all-time period, UTC day for daily rows, human/agent board, optional locale scope, one-based position, paid-rank amount/currency, source version, and `as_of`. A legacy row may carry a null tag id only while the confirmed slug-only compatibility adapter is active. Missing or unsupported Feature 006 dimensions are unavailable, never guessed from profile links or claims.

## OutboundAttribution

The normalized signed final destination query is defined by `contracts/outbound-attribution.schema.json`.

Signing input is a length-framed, UTF-8 canonical tuple of: attribution version, link id, destination fingerprint, profile version, semantic digest, slot commitment version, canonical sorted `ever_now_*` key/value pairs excluding `ever_now_sig`, and key id. Percent-encoding occurs after signing the canonical values. Duplicate `ever_now_*` input is rejected; seller query keys outside the namespace are preserved. Exact dimensions, expiry, rotation, retention, and abuse settings remain GATE-018-005.

## ProfilePublicationEvent

`profile.publication.changed` is a minimal outbox event defined by `contracts/profile-event.schema.json`:

- event id, schema version, canonical handle, seller id, previous/new profile versions, semantic digest;
- changed section enum, source transaction id, occurred time, and source watermarks;
- no seller text, destination URL, buyer identity, credential, IP, or verification subject.

Consumers use it to invalidate/re-read; it is not a second profile payload. Feature 004 transports it.

## State transitions

### Profile aggregate

Feature 009 owns `absent -> draft/private -> published`; Feature 017 supplies the authoritative `retired` and independently reissued identity transitions. Feature 019 may project a published profile as `under_review` with suppressed content. A Feature 003 listing pause changes the offer, not the identity publication state.

`published -> retired` evicts public snapshot/cache/sitemap eligibility and resolves the old root URL as D88 reason-free 410. There is no automatic release transition. Only exact Feature 011 `identity.handle.release_retired@1` with `staff.handle_retired.release`, calling Feature 007's still-gated compare-and-set port, may produce `retired -> released`; Feature 018 owns no release mutation. A subsequent claim creates a new identity generation and therefore a new profile aggregate with no inherited profile version/digest, links, proofs, ranks, sales, feedback, assets, redirects, caches, or history. Reserved handles remain outside this machine and return D84 reason-free 404.

### Verification

`unverified -> pending -> verified -> revoked|expired`

Any destination change returns the new link binding to `unverified`. A duplicate identical Feature-018 link-verifier result is idempotent; a different result under the same event/idempotency key is a conflict.

### Redirect

`received -> context_validated -> link_resolved -> destination_revalidated -> redirect_committed -> instrumentation_enqueued`

Any failure before `redirect_committed` creates neither redirect nor public count. Instrumentation failure after redirect does not rewrite navigation truth.

## Index and query obligations

- `(handle)` unique/canonical profile lookup with publication-state eligibility.
- `(seller_id, position)` bounded public link list and `(link_id)` redirect lookup.
- `(provider_event_id)` unique when present and `(intent_id, state)` replay lookup.
- `(seller_id, version, semantic_digest)` historic snapshot/evidence lookup under retention policy; profile version alone cannot distinguish imported-owner changes.
- `(publication_state, handle)` keyset profile sitemap enumeration with source-derived `updated_at`.
- No unbounded scans or `OFFSET` traversal at 100,000 profiles/800,000 links.

Every index is justified by `EXPLAIN (ANALYZE, BUFFERS)` on the exact deterministic corpus.
